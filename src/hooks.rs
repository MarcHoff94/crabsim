//! User code's hooks in a run (ADR 0029, spec issue 156): where a run calls user code, what the
//! code is told, what it may answer, and what it may do to the run.
//!
//! The engine knows user code only as `Hooks`, a trait. Whatever runs the code, such as a
//! WebAssembly host, implements it outside the engine, so a run without hooks carries nothing of
//! it. An object never calls user code itself: at a hook point it notes a `HookCall` in its event
//! context, and the run makes the call right after the event, with the whole run at hand
//! (`HookRun`). Calls that a hook's actions set off are noted the same way and run after it, in
//! order, at the same simulation time. Nothing goes through the event queue, so a model without
//! hooks keeps exactly its events and their order.

use crate::flows::MoveableUnit;
use crate::time::SimTime;

/// Which of the code's functions a hook runs: an opaque number the code's host gives out. The
/// engine only passes it back.
pub type HookFunction = u32;

/// Where along an MU a hook on entry or exit runs (the glossary's Trigger point). Between two
/// objects without geometry all three are the same instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerPoint {
    Front,
    BookingPoint,
    Rear,
}

/// Which trigger points a hook runs at: once for each one set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Triggers {
    pub front: bool,
    pub booking_point: bool,
    pub rear: bool,
}

impl Default for Triggers {
    /// The booking point alone: where the MU changes hands (ADR 0023).
    fn default() -> Triggers {
        Triggers { front: false, booking_point: true, rear: false }
    }
}

impl TriggerPoint {
    /// Its bit in a `Points` set.
    pub(crate) fn bit(self) -> Points {
        match self {
            TriggerPoint::Front => FRONT,
            TriggerPoint::BookingPoint => BOOKING_POINT,
            TriggerPoint::Rear => REAR,
        }
    }

    pub const ALL: [TriggerPoint; 3] = [TriggerPoint::Front, TriggerPoint::BookingPoint, TriggerPoint::Rear];
}

/// A set of trigger points, a bit each: which of a move's moments are now.
pub(crate) type Points = u8;
pub(crate) const FRONT: Points = 1;
pub(crate) const BOOKING_POINT: Points = 2;
pub(crate) const REAR: Points = 4;
pub(crate) const ALL_POINTS: Points = FRONT | BOOKING_POINT | REAR;

impl Triggers {
    /// The trigger points set, front first.
    pub fn points(self) -> impl Iterator<Item = TriggerPoint> {
        [(self.front, TriggerPoint::Front), (self.booking_point, TriggerPoint::BookingPoint), (self.rear, TriggerPoint::Rear)]
            .into_iter()
            .filter_map(|(set, point)| set.then_some(point))
    }
}

/// A function and the trigger points it runs at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hook {
    pub function: HookFunction,
    pub triggers: Triggers,
}

impl Hook {
    /// At the booking point alone.
    pub fn new(function: HookFunction) -> Hook {
        Hook { function, triggers: Triggers::default() }
    }
}

/// An object's hooks. A Drain has only `on_entry`, and a Source's entry is its MU being created.
///
/// At a conveyor or cross conveyor, and at an object taking an MU from one or handing one to one,
/// the trigger points are three moments (spec issue 156, PR 1b): the MU's front, booking point and
/// rear crossing the end of the one giving it, which is the start of the one taking it. Between two
/// objects without geometry they are one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectHooks {
    /// As an MU comes in.
    pub on_entry: Option<Hook>,
    /// As an MU leaves, after it has moved on.
    pub on_exit: Option<Hook>,
    /// Chooses the successor when an MU wants to leave, instead of the object's own distribution
    /// strategy, which its answer `Decision::Default` hands the choice back to.
    pub distribution: Option<HookFunction>,
    /// Asks the distribution as the MU comes in, at this trigger point, rather than when it wants
    /// to leave: the moment moved, at the user's own risk. The answer is kept with the MU until it
    /// leaves, and an MU with none, such as a starting MU, is asked when it wants to leave. A cross
    /// conveyor's distribution always runs as it lets the MU in.
    pub distribution_on_entry: Option<TriggerPoint>,
    /// Its observer (ADR 0038), by its place in the table's observers.
    pub on_change: Option<ObserverId>,
    /// A Station's process time by code (ADR 0044): asked once for each MU as it enters, how long
    /// it is worked on, before the hook on entry, which may still change it. A work plan step's own
    /// time wins, and the function isn't asked then. The Station's process time lines are read
    /// first, so `Decision::Default` hands back to them. Not asked for a part an Assembly station
    /// loads, on an Indexing table, whose places have their own times, or for a starting MU.
    pub process_time: Option<HookFunction>,
}

/// An observer's place in a `HookTable`'s observers.
pub type ObserverId = u32;

/// An attribute an observer's row watches (ADR 0038 as amended on 2026-12-17): an object's state
/// as a whole, one of its states as yes/no, the MUs it holds or its process time, or an MU's
/// attribute. Each changes only at events, or by an action of code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// The object's state, a stop by hand reading as failed.
    State,
    /// Whether the object is in this state, yes or no: it calls only as the state is entered or
    /// left.
    Is(crate::rules::StateName),
    /// How many MUs the object holds.
    Mus,
    /// A Station's process time.
    ProcessTime,
    /// An MU's value of an attribute its class declares, or an object's of one of its own
    /// (ADR 0044).
    Attribute(crate::attributes::AttributeId),
}

/// An observed attribute's value, before or after a change, as its type has it.
#[derive(Debug, Clone, Copy)]
pub enum Value {
    State(crate::rules::StateName),
    Bool(bool),
    Int(i64),
    Time(SimTime),
    /// An attribute's value as the run holds it (ADR 0036): its type, and how to read it, is
    /// the model's.
    Number(f64),
}

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::State(a), Value::State(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Time(a), Value::Time(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }
}

// A number is compared by its bits, so a value always equals itself.
impl Eq for Value {}

/// One row of an observer: an attribute, and the function called at each of its changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub attribute: Observed,
    pub function: HookFunction,
}

/// User code called when attributes of an object, or of each MU of some classes, change (ADR
/// 0038): a row for each attribute it observes, at most one each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Observer {
    pub rows: Vec<Row>,
}

impl Observer {
    /// Its rows, the first kept where two observe one attribute.
    pub fn new(rows: impl IntoIterator<Item = Row>) -> Observer {
        let mut kept: Vec<Row> = Vec::new();
        for row in rows {
            if kept.iter().all(|other| other.attribute != row.attribute) {
                kept.push(row);
            }
        }
        Observer { rows: kept }
    }

    /// The function of its row on this attribute, if it has one.
    #[inline]
    pub fn function(&self, attribute: Observed) -> Option<HookFunction> {
        self.rows.iter().find(|row| row.attribute == attribute).map(|row| row.function)
    }
}

impl crate::rules::StateName {
    /// Its bit in a set of states.
    pub fn bit(self) -> u16 {
        use crate::rules::StateName::*;
        1 << match self {
            Busy => 0,
            Blocked => 1,
            Idle => 2,
            Receiving => 3,
            Loading => 4,
            Unloading => 5,
            WaitingForParts => 6,
            Failed => 7,
            Paused => 8,
        }
    }
}

/// A moment in a run's life, around crabsim's own Init and Reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    /// Objects in their default state, nothing queued.
    BeforeInit,
    /// Every object's Init done, its first events queued.
    AfterInit,
    /// The run that ended still there, and the code's memory: it may only read and log.
    BeforeReset,
    /// Objects back in their default state, the code's memory fresh.
    AfterReset,
}

impl Lifecycle {
    pub const ALL: [Lifecycle; 4] = [Lifecycle::BeforeInit, Lifecycle::AfterInit, Lifecycle::BeforeReset, Lifecycle::AfterReset];

    fn index(self) -> usize {
        self as usize
    }
}

/// Why the code is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallKind {
    /// The MU came into `object`.
    Entry { object: u32, mu: MoveableUnit, at: TriggerPoint },
    /// The MU left `object` for `to`.
    Exit { object: u32, mu: MoveableUnit, at: TriggerPoint, to: u32 },
    /// The MU wants to leave `object`: which successor gets it? Answered with a `Decision`.
    Distribution { object: u32, mu: MoveableUnit },
    /// The MU came into `object`, a Station: how long is it worked on? Answered with
    /// `Decision::Time`.
    ProcessTime { object: u32, mu: MoveableUnit },
    Lifecycle(Lifecycle),
    /// A timer the code started with `HookRun::call_at`, with the number it gave.
    Timer { data: u32 },
    /// An observed attribute changed from `old` to `new` (ADR 0038): of `object`, or of `mu`, which
    /// `object` holds or carries. The observer's row on `attribute` is called.
    Changed { object: u32, mu: Option<MoveableUnit>, attribute: Observed, old: Value, new: Value },
}

/// One call of user code. The MU it is about is a copy, so code can read it even where the MU is
/// gone by the time it runs, such as in a Drain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookCall {
    pub function: HookFunction,
    pub kind: CallKind,
}

/// The answer of a distribution, or of a process time by code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// This successor, by object id, which the MU then waits for alone.
    Successor(u32),
    /// The object keeps the MU until code moves it.
    Hold,
    /// The object's own distribution strategy chooses, as without code; the Station's own process
    /// time holds, or its lines'.
    Default,
    /// The MU is worked on this long: only for `CallKind::ProcessTime`.
    Time(SimTime),
}

/// User code failed: its own message, such as a panic's. The run ends with `RunError::Hook`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookError(pub String);

/// How a hook function's calls went at one object, or at none for the model's hooks and
/// timers: how many, the fuel they burnt and the wall time they took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookFigures {
    /// `<module>.<function>`.
    pub function: String,
    pub object: Option<u32>,
    pub calls: u64,
    pub fuel: u64,
    pub wall: std::time::Duration,
}

/// Where a run stops when user code is called (spec issue 156, PRs 4 and 3c): on calls of one
/// hook function, at one object, of one kind of hook, of one observer row, from a time on, or any
/// of them together; none is every call. With `nth`, only at the nth call that matches. Never the model's hooks
/// around Init and Reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Breakpoint {
    pub function: Option<HookFunction>,
    pub object: Option<u32>,
    /// Only calls of this kind of hook.
    pub hook: Option<HookPoint>,
    /// Only observers' calls of their row on this attribute (ADR 0038): with `object`, one row.
    pub attribute: Option<Observed>,
    /// Only calls at this time or later.
    pub from: SimTime,
    /// Only the nth matching call, counted from 1.
    pub nth: Option<u64>,
}

/// Something user code did through the run during a call a debugger watched.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    MoveMu { mu: u32, to: u32 },
    PlaceMu { mu: u32, to: u32, at: f64, point: TriggerPoint },
    SetProcessTime { object: u32, process_time: SimTime },
    SetWorkTime { object: u32, mu: u32, work: SimTime },
    Pause { object: u32, on: bool },
    Stop { object: u32, on: bool },
    CallAt { after: SimTime, function: HookFunction, data: u32 },
    /// Sets an MU's attribute (ADR 0036).
    SetValue { mu: u32, attribute: crate::attributes::AttributeId, value: f64 },
    /// Sets an object's own attribute (ADR 0044).
    SetObjectValue { object: u32, attribute: crate::attributes::AttributeId, value: f64 },
    /// Sets a cell of a table (ADR 0044), its column and row counted from 0, to nothing with `NAN`.
    SetCell { table: crate::tables::TableId, column: u32, row: u32, value: f64 },
    AppendRow { table: crate::tables::TableId, values: Vec<f64> },
    DeleteRow { table: crate::tables::TableId, row: u32 },
    /// Changes several rows of a table at once (ADR 0047).
    ChangeTable { table: crate::tables::TableId, change: crate::tables::TableChange },
    /// Gives a table its class's rows again.
    RestoreTable { table: crate::tables::TableId },
    /// Loads an MU onto a carrier, at a place or its first free one.
    LoadOnto { mu: u32, carrier: u32, place: Option<u32> },
    /// Takes a carried MU off its carrier into an object.
    UnloadTo { mu: u32, to: u32 },
}

/// An action, with why the run refused it if it did.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionTaken {
    pub action: Action,
    pub refused: Option<String>,
}

/// What one call did, as a debugger is shown it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallReport {
    /// A distribution's or a process time's answer.
    pub decision: Option<Decision>,
    /// What the code read, with what it found.
    pub read: Vec<crate::decisions::Read>,
    pub actions: Vec<ActionTaken>,
}

/// A kind of hook, as a breakpoint names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookPoint {
    Entry,
    Exit,
    Distribution,
    ProcessTime,
    Timer,
    Changed,
}

impl HookPoint {
    /// The kind of hook a call is of, none for the model's hooks around Init and Reset.
    pub fn of(kind: &CallKind) -> Option<HookPoint> {
        match kind {
            CallKind::Entry { .. } => Some(HookPoint::Entry),
            CallKind::Exit { .. } => Some(HookPoint::Exit),
            CallKind::Distribution { .. } => Some(HookPoint::Distribution),
            CallKind::ProcessTime { .. } => Some(HookPoint::ProcessTime),
            CallKind::Timer { .. } => Some(HookPoint::Timer),
            CallKind::Changed { .. } => Some(HookPoint::Changed),
            CallKind::Lifecycle(_) => None,
        }
    }
}

impl Breakpoint {
    /// Whether this call, at `time`, matches the breakpoint, its count aside.
    pub fn holds_for(&self, call: &HookCall, time: SimTime) -> bool {
        let Some(point) = HookPoint::of(&call.kind) else { return false };
        let object = match &call.kind {
            CallKind::Entry { object, .. } | CallKind::Exit { object, .. } | CallKind::Distribution { object, .. } | CallKind::ProcessTime { object, .. } | CallKind::Changed { object, .. } => Some(*object),
            _ => None,
        };
        self.function.is_none_or(|function| function == call.function)
            && self.object.is_none_or(|wanted| object == Some(wanted))
            && self.hook.is_none_or(|hook| hook == point)
            && self.attribute.is_none_or(|wanted| matches!(call.kind, CallKind::Changed { attribute, .. } if attribute == wanted))
            && time >= self.from
    }
}

/// The call a run stopped at, after the event it came from and all its calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakHit {
    pub call: HookCall,
    pub time: SimTime,
    /// The function's name, `<module>.<function>`, as the code gives it.
    pub function: Option<String>,
}

/// A line user code logged, kept by a run whose recording names `OccurrenceType::Logged`, for a
/// live session's log window (`SimulationRun::take_log_lines`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedLine {
    pub time: SimTime,
    /// The object of the call that logged it: none for the model's hooks and timers.
    pub object: Option<u32>,
    /// `<module>.<function>`.
    pub function: String,
    pub message: String,
}

/// Why the run refused an action, which the code is told and may act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Refusal {
    pub(crate) fn new(reason: impl Into<String>) -> Refusal {
        Refusal(reason.into())
    }
}

/// User code, as a run sees it. One instance lives for the run: its memory is kept between calls,
/// cleared at Reset, and copied into every checkpoint, so going back stays exact.
pub trait Hooks: Send + Sync {
    /// Runs the call. A distribution or process time call answers with a decision, and no answer
    /// means `Default`.
    /// Every other call's answer is ignored.
    fn call(&mut self, call: &HookCall, run: &mut crate::simulation_run::HookRun<'_>) -> Result<Option<Decision>, HookError>;
    /// Clears the code's memory, between the hooks before and after Reset.
    fn clear(&mut self);
    /// A copy for a checkpoint, which continues exactly as this one would.
    fn clone_hooks(&self) -> Box<dyn Hooks>;
    /// How each function's calls went at each object so far, for a live session's Performance
    /// window. None by default.
    fn figures(&self) -> Vec<HookFigures> {
        Vec::new()
    }
    /// A hook function's name, `<module>.<function>`, if the code knows it.
    fn function_name(&self, _function: HookFunction) -> Option<String> {
        None
    }
    /// The code itself, for a caller that knows its type and reads what it kept, such as how
    /// long its calls took or what it logged. Never asked during a run.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
    /// The same, to take what it kept.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
}

impl Clone for Box<dyn Hooks> {
    fn clone(&self) -> Box<dyn Hooks> {
        self.clone_hooks()
    }
}

/// Which objects have which hooks, and the model's lifecycle hooks: fixed for a run, and shared
/// with every event's context, which reads it at each entry and exit.
#[derive(Debug, Clone, Default)]
pub struct HookTable {
    /// By object id. Shorter than the model where the last objects have none.
    objects: Vec<ObjectHooks>,
    lifecycle: [Option<HookFunction>; 4],
    /// Observers (ADR 0038), which objects and MU kinds name by their place.
    observers: Vec<Observer>,
    /// By MU kind, its class's observer. Shorter than the kinds where the last have none.
    mu_kinds: Vec<Option<ObserverId>>,
    /// By object id, whether it is a conveyor or cross conveyor, whose geometry spreads a move's
    /// trigger points over time. Given when a run is built.
    belts: Vec<bool>,
}

impl HookTable {
    pub fn set_object(&mut self, id: u32, hooks: ObjectHooks) {
        let id = id as usize;
        if self.objects.len() <= id {
            self.objects.resize(id + 1, ObjectHooks::default());
        }
        self.objects[id] = hooks;
    }

    /// Adds an observer, for objects and MU kinds to name.
    pub fn add_observer(&mut self, observer: Observer) -> ObserverId {
        self.observers.push(observer);
        self.observers.len() as ObserverId - 1
    }

    /// Gives every MU of the kind an observer, replacing any it had.
    pub fn set_mu_kind_observer(&mut self, kind: crate::flows::MuKindId, observer: Option<ObserverId>) {
        let kind = kind as usize;
        if self.mu_kinds.len() <= kind {
            self.mu_kinds.resize(kind + 1, None);
        }
        self.mu_kinds[kind] = observer;
    }

    pub fn observer(&self, id: ObserverId) -> &Observer {
        &self.observers[id as usize]
    }

    /// The observer of MUs of this kind.
    pub fn mu_kind_observer(&self, kind: crate::flows::MuKindId) -> Option<&Observer> {
        self.mu_kinds.get(kind as usize).copied().flatten().map(|id| self.observer(id))
    }

    /// Whether some MU kind has an observer.
    pub fn observes_mus(&self) -> bool {
        self.mu_kinds.iter().any(Option::is_some)
    }

    /// The objects with an observer whose values the run looks at after events, and its id, in id
    /// order: one with rows on own attributes alone (ADR 0044) needs none, since only an action of
    /// code or from outside changes those, which notes their calls.
    pub(crate) fn observed_objects(&self) -> impl Iterator<Item = (u32, ObserverId)> + '_ {
        let looked_at = |observer: &ObserverId| self.observer(*observer).rows.iter().any(|row| !matches!(row.attribute, Observed::Attribute(_)));
        self.objects.iter().enumerate().filter_map(move |(id, hooks)| hooks.on_change.filter(looked_at).map(|observer| (id as u32, observer)))
    }

    /// The object's observer.
    pub(crate) fn object_observer(&self, id: u32) -> Option<&Observer> {
        self.object(id).on_change.map(|observer| self.observer(observer))
    }

    pub fn set_lifecycle(&mut self, moment: Lifecycle, function: Option<HookFunction>) {
        self.lifecycle[moment.index()] = function;
    }

    /// Says which objects are conveyors or cross conveyors, by id.
    pub(crate) fn set_belts(&mut self, belts: Vec<bool>) {
        self.belts = belts;
    }

    /// Whether the object is a conveyor or cross conveyor.
    pub(crate) fn is_belt(&self, id: u32) -> bool {
        self.belts.get(id as usize).copied().unwrap_or(false)
    }

    pub fn object(&self, id: u32) -> ObjectHooks {
        self.objects.get(id as usize).copied().unwrap_or_default()
    }

    pub fn lifecycle(&self, moment: Lifecycle) -> Option<HookFunction> {
        self.lifecycle[moment.index()]
    }

    /// Whether anything at all would call code.
    pub fn is_empty(&self) -> bool {
        self.lifecycle.iter().all(Option::is_none) && self.objects.iter().all(|hooks| *hooks == ObjectHooks::default()) && !self.observes_mus()
    }

    /// The objects with a distribution hook, and its function.
    pub(crate) fn distributions(&self) -> impl Iterator<Item = (u32, HookFunction)> + '_ {
        self.objects.iter().enumerate().filter_map(|(id, hooks)| hooks.distribution.map(|function| (id as u32, function)))
    }
}

/// The call, as a run error names it.
pub fn describe(call: &HookCall) -> String {
    match &call.kind {
        CallKind::Entry { object, mu, .. } => format!("the hook on entry of object {object}, for MU {}", mu.id),
        CallKind::Exit { object, mu, .. } => format!("the hook on exit of object {object}, for MU {}", mu.id),
        CallKind::Distribution { object, mu } => format!("the distribution hook of object {object}, for MU {}", mu.id),
        CallKind::ProcessTime { object, mu } => format!("the process time by code of object {object}, for MU {}", mu.id),
        CallKind::Lifecycle(moment) => format!("the hook {}", match moment {
            Lifecycle::BeforeInit => "before Init",
            Lifecycle::AfterInit => "after Init",
            Lifecycle::BeforeReset => "before Reset",
            Lifecycle::AfterReset => "after Reset",
        }),
        CallKind::Timer { data } => format!("a timer ({data})"),
        CallKind::Changed { object, mu: Some(mu), .. } => format!("the observer of MU {}'s class, at object {object}", mu.id),
        CallKind::Changed { object, mu: None, .. } => format!("the observer of object {object}"),
    }
}

/// An object whose successor code chooses: its function, the strategy `Decision::Default` hands
/// back to, and what it was asked and answered about its MUs. Boxed in `Distributing`, so only
/// objects with a distribution hook pay for it.
#[derive(Debug, Clone)]
pub struct Coded {
    pub function: HookFunction,
    /// The object's own strategy: round robin, weighted or by destination.
    pub builtin: crate::flows::Distributing,
    /// The MU a call is due or running for, so one MU is asked about once.
    pub(crate) asked: Option<u32>,
    /// The answers for MUs it holds or is taking, each kept until its MU leaves: one at a time
    /// when it is asked as an MU wants to leave, and one for each MU it holds when the moment has
    /// moved to their entry.
    pub(crate) decided: Vec<(u32, Decision)>,
}

impl Coded {
    pub fn new(function: HookFunction, builtin: crate::flows::Distributing) -> Coded {
        Coded { function, builtin, asked: None, decided: Vec::new() }
    }

    /// What was asked and answered goes, as at Reset.
    pub(crate) fn forget(&mut self) {
        self.asked = None;
        self.decided.clear();
    }

    /// The answer for this MU, if there is one.
    pub(crate) fn decision(&self, mu: u32) -> Option<Decision> {
        self.decided.iter().find(|&&(decided, _)| decided == mu).map(|&(_, decision)| decision)
    }

    /// Keeps the answer for this MU, in place of any it had.
    pub(crate) fn decide(&mut self, mu: u32, decision: Decision) {
        match self.decided.iter_mut().find(|(decided, _)| *decided == mu) {
            Some(kept) => kept.1 = decision,
            None => self.decided.push((mu, decision)),
        }
    }

    /// The MU has left, or been taken out: its answer goes.
    pub(crate) fn forget_mu(&mut self, mu: u32) {
        self.decided.retain(|&(decided, _)| decided != mu);
        if self.asked == Some(mu) {
            self.asked = None;
        }
    }

    /// Whether a call is due or running for this MU and has no answer yet.
    pub(crate) fn awaits(&self, mu: u32) -> bool {
        self.asked == Some(mu) && self.decision(mu).is_none()
    }
}
