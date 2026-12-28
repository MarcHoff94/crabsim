//! The picture: what the user currently knows about a simulation run at shown time, rebuilt from
//! a live session's outputs. It says what is where and since when, and nothing about how
//! that is drawn, so a 2D view, a 3D view and tests all read the same thing.
//!
//! It keeps what occurrences can keep current: each object's contents, process state, active
//! interruptions and remaining time. Statistics and waiting predecessors change without an
//! occurrence, so they come only from a full state, which a UI asks the session for.

use crate::flows::ProcessState;
use crate::live_session::SessionOutput;
use crate::report::{TableState, ActiveInterruption, ObjectKind, ObjectState, OccurrenceKind, RunState, Interruption};
use crate::time::SimTime;

/// What the user knows about a run at shown time. Feed it every output a session sends, in
/// order, through `observe`.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    shown: SimTime,
    has_state: bool,
    objects: Vec<ObjectPicture>,
    /// The MU kind of each MU in the model now, so a view draws it at its own size wherever it is
    /// (ADR 0021). An MU it doesn't know is of the built-in MU's kind, 0.
    kinds: std::collections::HashMap<u32, crate::flows::MuKindId>,
    /// The decisions made for each MU in the run, the latest `DECISIONS_KEPT` of each, with where
    /// it went, while the session records them (ADR 0030's decision record). An MU's go once it
    /// leaves the run, so memory stays flat.
    decisions: std::collections::HashMap<u32, Vec<crate::decisions::Made>>,
    /// The decisions the session sent just before the occurrences that stand for them, each taken
    /// by its `Decided` occurrence in turn.
    pending: std::collections::VecDeque<crate::decisions::RecordedDecision>,
    /// What each carrier carries directly, in place order: each MU's place and id (ADR 0036). A
    /// carried MU is drawn on its carrier, wherever the carrier is.
    loads: std::collections::HashMap<u32, Vec<(u32, u32)>>,
}

/// How many of an MU's latest decisions the picture keeps: an MU waiting at an object with rules
/// is decided for again on every retry.
pub const DECISIONS_KEPT: usize = 20;

/// What the picture knows about one material-flow object.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectPicture {
    id: u32,
    kind: ObjectKind,
    successors: Vec<u32>,
    contents: Vec<u32>,
    process: ProcessState,
    /// When each active interruption began, by `Interruption::index`.
    interrupted_since: [Option<SimTime>; 3],
    /// Which failure profiles are failing, so that the object stays failed until the last ends.
    failing: Vec<u8>,
    /// Each MU in work, in the order it came in, with when its work completes, or while
    /// stopped the work left on it, frozen. A Station with capacity has several, a Source the
    /// MU it is making.
    work: Vec<(u32, SimTime)>,
    /// Each MU on a conveyor, front first, and how it moves (ADR 0022).
    motion: Vec<Motion>,
    /// The MUs it reserved a place for, which a conveyor is handing over (ADR 0023).
    reserved: Vec<u32>,
    /// An Indexing table's places and the MU on each (ADR 0034), once it has a state.
    table: Option<Box<TableState>>,
}

/// How an MU on a conveyor moves, from its latest `MotionPlanned`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub mu_id: u32,
    pub kind: crate::flows::MuKindId,
    /// Where its front was at `since`, in metres from the start.
    pub front: f64,
    /// Metres per second, 0 standing.
    pub speed: f64,
    pub since: SimTime,
    /// It lies across its way, its width along the belt, having turned at a cross conveyor.
    pub crosswise: bool,
    /// On a cross conveyor, the side its way starts from, which `front` counts from.
    pub from_side: Option<crate::materialflow_objects::Side>,
}

impl Motion {
    /// Where its front is at `now`.
    pub fn front_at(&self, now: SimTime) -> f64 {
        self.front + self.speed * now.saturating_sub(self.since).as_millis() as f64 / 1000.0
    }
}

impl Picture {
    /// An empty picture, before a session has reported any state.
    pub fn new() -> Picture {
        Picture::default()
    }

    /// Takes in one output. A full state replaces the whole picture, as after Init, Reset
    /// or going back. Occurrences update it, but only once it has a state: Init's occurrences
    /// arrive before Init's state, which already includes them.
    pub fn observe(&mut self, output: &SessionOutput) {
        match output {
            SessionOutput::State(state) => self.take_state(state),
            SessionOutput::Decisions(decisions) => self.pending.extend(decisions.iter().cloned()),
            SessionOutput::Occurrences(occurrences) if self.has_state => {
                for occurrence in occurrences {
                    self.apply(&occurrence.kind, occurrence.time);
                    self.shown = self.shown.max(occurrence.time);
                }
                self.pending.clear();
            }
            SessionOutput::ShownTime(time) => self.shown = *time,
            SessionOutput::Occurrences(_) => self.pending.clear(),
            SessionOutput::Status(_)
            | SessionOutput::LogLines(_)
            | SessionOutput::Files(_)
            | SessionOutput::FutureDropped(_)
            | SessionOutput::Performance(_)
            | SessionOutput::Breakpoint(_)
            | SessionOutput::Error(_)
            | SessionOutput::StepBackTarget { .. } => {}
        }
    }

    /// The simulation time the picture shows.
    pub fn shown(&self) -> SimTime {
        self.shown
    }

    /// Whether a full state has arrived. Until then the picture has no objects.
    pub fn has_state(&self) -> bool {
        self.has_state
    }

    /// Every object, indexed by id.
    pub fn objects(&self) -> &[ObjectPicture] {
        &self.objects
    }

    pub fn object(&self, id: u32) -> Option<&ObjectPicture> {
        self.objects.get(id as usize)
    }

    /// The MU kind of the MU `mu_id`: the built-in MU's, 0, for one it doesn't know.
    pub fn kind_of(&self, mu_id: u32) -> crate::flows::MuKindId {
        self.kinds.get(&mu_id).copied().unwrap_or(0)
    }

    /// What the carrier carries directly, in place order, as each MU's place and id: empty if it
    /// carries nothing (ADR 0036).
    pub fn load_of(&self, carrier: u32) -> &[(u32, u32)] {
        self.loads.get(&carrier).map_or(&[], Vec::as_slice)
    }

    /// The latest decisions made for the MU while it is in the run, oldest first, each with where
    /// it went: empty unless the session records the decision record, as a live session does.
    pub fn decisions_of(&self, mu_id: u32) -> &[crate::decisions::Made] {
        self.decisions.get(&mu_id).map_or(&[], Vec::as_slice)
    }

    fn take_state(&mut self, state: &RunState) {
        self.shown = state.time;
        self.has_state = true;
        self.objects = state.objects.iter().map(|object| ObjectPicture::from_state(object, state.time)).collect();
        self.kinds = state
            .objects
            .iter()
            .flat_map(|object| {
                object
                    .contents
                    .iter()
                    .copied()
                    .zip(object.content_kinds.iter().copied())
            })
            .chain(state.loads.iter().flat_map(|load| {
                load.carried
                    .iter()
                    .map(|carried| (carried.mu_id, carried.kind))
            }))
            .collect();
        self.loads = state
            .loads
            .iter()
            .map(|load| {
                (
                    load.carrier,
                    load.carried
                        .iter()
                        .map(|carried| (carried.place, carried.mu_id))
                        .collect(),
                )
            })
            .collect();
        // A state asked for keeps what was decided so far; going back or Reset drops what came
        // after it and the MUs no longer in the run.
        if !self.decisions.is_empty() {
            let held: std::collections::HashSet<u32> = state.objects.iter().flat_map(|object| object.contents.iter().copied()).collect();
            self.decisions.retain(|mu, made| {
                made.retain(|made| made.time <= state.time);
                held.contains(mu) && !made.is_empty()
            });
        }
    }

    /// Keeps the decision record's decisions by MU, and where each MU went.
    fn follow_decisions(&mut self, kind: &OccurrenceKind, now: SimTime) {
        match kind {
            OccurrenceKind::Decided { .. } => {
                let Some(decision) = self.pending.pop_front() else { return };
                let made = self.decisions.entry(decision.mu).or_default();
                if made.len() == DECISIONS_KEPT {
                    made.remove(0);
                }
                made.push(crate::decisions::Made { time: now, decision, went_to: None });
            }
            OccurrenceKind::MuMoved { mu_id, from, to } => {
                if let Some(made) = self.decisions.get_mut(mu_id) {
                    crate::decisions::moved(made, *mu_id, *from, *to);
                }
            }
            OccurrenceKind::MuLeft { mu_id, .. } => {
                self.decisions.remove(mu_id);
            }
            _ => {}
        }
    }

    fn apply(&mut self, kind: &OccurrenceKind, now: SimTime) {
        if !self.decisions.is_empty() || matches!(kind, OccurrenceKind::Decided { .. }) {
            self.follow_decisions(kind, now);
        }
        let objects = &mut self.objects;
        match *kind {
            OccurrenceKind::RunInitialised => {}
            OccurrenceKind::MuCreated { mu_id, at, duration, kind } => {
                self.kinds.insert(mu_id, kind);
                let object = &mut objects[at as usize];
                object.contents = vec![mu_id];
                object.process = ProcessState::Processing;
                object.work = vec![(mu_id, now + duration)];
            }
            OccurrenceKind::MuMoved { mu_id, from, to } => {
                let object = &mut objects[from as usize];
                object.contents.retain(|&id| id != mu_id);
                object.work.retain(|&(id, _)| id != mu_id);
                // A Station with capacity may still have MUs in work, or with none in work hold only
                // finished MUs that were refused, so it stays blocked: the run reports no change.
                object.process = if !object.work.is_empty() {
                    ProcessState::Processing
                } else if object.kind == ObjectKind::Station && object.process == ProcessState::Blocked && !object.contents.is_empty() {
                    ProcessState::Blocked
                } else {
                    ProcessState::Idle
                };
                object.motion.retain(|motion| motion.mu_id != mu_id);
                if let Some(table) = object.table.as_deref_mut() {
                    table.places.iter_mut().filter(|place| **place == Some(mu_id)).for_each(|place| *place = None);
                }
                object.hold();
                object.follow_belt();
                if let Some(object) = objects.get_mut(to as usize) {
                    object.contents.push(mu_id);
                    if let Some(table) = object.table.as_deref_mut() {
                        let load = usize::from(table.load_place);
                        table.places[load] = Some(mu_id);
                    }
                    // An MU it was receiving has arrived.
                    object.reserved.retain(|&id| id != mu_id);
                    if object.reserved.is_empty() && object.process == ProcessState::Receiving {
                        object.process = ProcessState::Idle;
                    }
                    object.hold();
                    object.follow_belt();
                }
            }
            OccurrenceKind::MuLeft { mu_id, at, .. } => {
                objects[at as usize].contents.retain(|&id| id != mu_id);
                self.kinds.remove(&mu_id);
                // A Drain deletes what the MU carries with it.
                if !self.loads.is_empty() {
                    let mut carriers = vec![mu_id];
                    while let Some(carrier) = carriers.pop() {
                        for (_, carried) in self.loads.remove(&carrier).unwrap_or_default() {
                            self.kinds.remove(&carried);
                            carriers.push(carried);
                        }
                    }
                }
            }
            OccurrenceKind::WorkStarted { mu_id, at, duration } => {
                let object = &mut objects[at as usize];
                object.process = ProcessState::Processing;
                // An MU a Station received while interrupted waits with all its work left. Work
                // started again on an MU, as on an Assembly station's parts, replaces what it had.
                let until = if object.is_interrupted() {
                    duration
                } else {
                    now + duration
                };
                match object.work.iter_mut().find(|(id, _)| *id == mu_id) {
                    Some(work) => work.1 = until,
                    None => object.work.push((mu_id, until)),
                }
            }
            OccurrenceKind::Loaded {
                carrier,
                mu,
                place,
                kind,
                at,
            } => {
                let object = &mut objects[at as usize];
                object.contents.retain(|&id| id != mu);
                object.work.retain(|&(id, _)| id != mu);
                self.kinds.insert(mu, kind);
                let load = self.loads.entry(carrier).or_default();
                let at = load.partition_point(|&(taken, _)| taken < place);
                load.insert(at, (place, mu));
            }
            OccurrenceKind::Unloaded { carrier, mu, at } => {
                if let Some(load) = self.loads.get_mut(&carrier) {
                    load.retain(|&(_, carried)| carried != mu);
                    if load.is_empty() {
                        self.loads.remove(&carrier);
                    }
                }
                objects[at as usize].contents.push(mu);
            }
            OccurrenceKind::WaitingForParts { object_id } => {
                let object = &mut objects[object_id as usize];
                object.process = ProcessState::WaitingForParts;
                object.work.clear();
            }
            OccurrenceKind::Handling { at, loading, .. } => {
                objects[at as usize].process = if loading { ProcessState::Loading } else { ProcessState::Unloading };
            }
            OccurrenceKind::Indexing { object_id, .. } => {
                let object = &mut objects[object_id as usize];
                object.process = ProcessState::Processing;
                if let Some(table) = object.table.as_deref_mut() {
                    table.indexing = true;
                }
            }
            OccurrenceKind::Indexed { object_id } => {
                let object = &mut objects[object_id as usize];
                // Every MU moves on a place, and its work there starts afresh with the WorkStarted
                // that follow.
                object.work.clear();
                if let Some(table) = object.table.as_deref_mut() {
                    table.places.rotate_right(1);
                    table.indexing = false;
                }
            }
            OccurrenceKind::Reserved { object_id, mu_id } => {
                let object = &mut objects[object_id as usize];
                object.reserved.push(mu_id);
                // A cross conveyor taking in a conveyor's MU is busy with it, not receiving.
                let taking = if object.kind == ObjectKind::CrossConveyor { ProcessState::Processing } else { ProcessState::Receiving };
                if matches!(
                    object.process,
                    ProcessState::Idle | ProcessState::WaitingForParts
                ) {
                    object.process = taking;
                }
            }
            OccurrenceKind::MotionPlanned { mu_id, at, front, speed, kind, crosswise, from_side } => {
                let object = &mut objects[at as usize];
                let motion = Motion { mu_id, kind, front: f64::from(front), speed: f64::from(speed), since: now, crosswise, from_side };
                match object.motion.iter_mut().find(|motion| motion.mu_id == mu_id) {
                    Some(known) => *known = motion,
                    None => object.motion.push(motion),
                }
                object.follow_belt();
            }
            OccurrenceKind::WorkFinished { mu_id, at } => objects[at as usize].work.retain(|&(id, _)| id != mu_id),
            // The decision record changes nothing an object shows.
            OccurrenceKind::Decided { .. } => {}
            OccurrenceKind::Blocked { object_id } => {
                // Work outranks blocking, so nothing is in work.
                let object = &mut objects[object_id as usize];
                object.process = ProcessState::Blocked;
                object.work.clear();
                object.follow_belt();
            }
            OccurrenceKind::Unblocked { object_id } => {
                // A Source unblocks by creating its next MU, which has already set what it is doing.
                let object = &mut objects[object_id as usize];
                if object.process == ProcessState::Blocked {
                    object.process = ProcessState::Idle;
                    object.hold();
                    object.follow_belt();
                }
            }
            OccurrenceKind::InterruptionBegan { object_id, cause, profile } => {
                let object = &mut objects[object_id as usize];
                // Only the first interruption of a stop freezes the work.
                if !object.is_interrupted() {
                    for (_, time) in &mut object.work {
                        *time = time.saturating_sub(now);
                    }
                }
                if object.interrupted_since[cause.index()].is_none() {
                    object.interrupted_since[cause.index()] = Some(now);
                }
                if let Some(profile) = profile {
                    if !object.failing.contains(&profile) {
                        object.failing.push(profile);
                    }
                }
            }
            OccurrenceKind::InterruptionEnded { object_id, cause, profile } => {
                let object = &mut objects[object_id as usize];
                // A full state can already include an end the run reports only after it, as when
                // a stop by hand is ended while halted and the window asks for a state: an end of
                // what isn't active changes nothing, as in the run itself, or the work left would
                // be counted from now twice.
                if object.interrupted_since[cause.index()].is_none() {
                    return;
                }
                if let Some(profile) = profile {
                    object.failing.retain(|&failing| failing != profile);
                }
                // A failure ends the object's failed state only when no profile is still failing.
                if cause != Interruption::Failed || object.failing.is_empty() {
                    object.interrupted_since[cause.index()] = None;
                }
                // Only the last interruption of a stop to end resumes the work.
                if !object.is_interrupted() {
                    for (_, time) in &mut object.work {
                        *time = now + *time;
                    }
                }
            }
        }
    }
}

impl ObjectPicture {
    fn from_state(state: &ObjectState, now: SimTime) -> ObjectPicture {
        let stopped = state.interrupted.is_some();
        ObjectPicture {
            id: state.id,
            kind: state.kind,
            successors: state.successors.clone(),
            contents: state.contents.clone(),
            process: state.process.clone(),
            interrupted_since: Interruption::ALL.map(|cause| {
                state.interruptions.iter().find(|interruption| interruption.cause == cause).map(|i| i.since)
            }),
            failing: state.failure_profiles.iter().filter(|profile| profile.failing_since.is_some()).map(|profile| profile.index).collect(),
            work: if state.work.is_empty() {
                // A Source reports only its time left, on the MU it holds.
                state.remaining.map(|left| (state.contents.first().copied().unwrap_or(u32::MAX), left)).into_iter().collect::<Vec<_>>()
            } else {
                state.work.iter().map(|work| (work.mu_id, work.left)).collect::<Vec<_>>()
            }
            .into_iter()
            .map(|(mu_id, left)| (mu_id, if stopped { left } else { now + left }))
            .collect(),
            motion: state
                .positions
                .iter()
                .map(|position| Motion { mu_id: position.mu_id, kind: position.kind, front: position.front, speed: position.speed, since: now, crosswise: position.crosswise, from_side: position.from_side })
                .collect(),
            reserved: Vec::new(),
            table: state.table.clone(),
        }
    }

    /// A conveyor is empty, moving MUs, or has every MU standing, which a run reports as blocked.
    fn follow_belt(&mut self) {
        // A cross conveyor's MU also stands while switching, when it is busy: it is blocked only
        // between its Blocked and Unblocked occurrences, and otherwise busy while it holds an MU.
        // With one coming in that a conveyor beside it holds, which it reserved the place for, it
        // is busy too. Busy with none of its own otherwise, releasing after a turned MU or with one
        // going out whose rear is still on it, says nothing, so it shows idle until a full state.
        if self.kind == ObjectKind::CrossConveyor && self.process != ProcessState::Blocked {
            self.process = if self.contents.is_empty() && self.reserved.is_empty() { ProcessState::Idle } else { ProcessState::Processing };
        }
        if self.kind == ObjectKind::Conveyor {
            self.process = if self.contents.is_empty() {
                ProcessState::Idle
            } else if self.motion.iter().any(|motion| motion.speed > 0.0) {
                ProcessState::Processing
            } else {
                ProcessState::Blocked
            };
        }
    }

    /// An Indexing table's places and the MU on each, once it has a state; `None` for any other
    /// object.
    pub fn table(&self) -> Option<&TableState> {
        self.table.as_deref()
    }

    /// Each MU on a conveyor, front first, and how it moves.
    pub fn motion(&self) -> &[Motion] {
        &self.motion
    }

    /// A Buffer that isn't blocked is holding while it has MUs, which a run reports as
    /// `Processing`, and otherwise empty. Nothing else changes for holding an MU.
    fn hold(&mut self) {
        if self.kind == ObjectKind::Buffer && self.process != ProcessState::Blocked {
            self.process = if self.contents.is_empty() { ProcessState::Idle } else { ProcessState::Processing };
        }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// The failure profiles failing now, by their place in the object's list.
    pub fn failing(&self) -> &[u8] {
        &self.failing
    }

    pub fn kind(&self) -> ObjectKind {
        self.kind
    }

    pub fn successors(&self) -> &[u32] {
        &self.successors
    }

    /// The MUs the object holds.
    pub fn contents(&self) -> &[u32] {
        &self.contents
    }

    pub fn process(&self) -> ProcessState {
        self.process.clone()
    }

    pub fn is_interrupted(&self) -> bool {
        self.interrupted_since.iter().any(Option::is_some)
    }

    /// Every active interruption, most serious first, with when it began.
    pub fn interruptions(&self) -> Vec<ActiveInterruption> {
        Interruption::ALL
            .into_iter()
            .filter_map(|cause| Some(ActiveInterruption { cause, since: self.interrupted_since[cause.index()]? }))
            .collect()
    }

    /// Why the object is interrupted: its most serious active interruption, as a run's state reports.
    pub fn interrupted(&self) -> Option<Interruption> {
        Interruption::ALL.into_iter().find(|cause| self.interrupted_since[cause.index()].is_some())
    }

    /// Time left until the object's current work completes at `now`, frozen during a stop. For a
    /// Station with several MUs in work, the soonest.
    pub fn remaining(&self, now: SimTime) -> Option<SimTime> {
        let soonest = self.work.iter().map(|&(_, time)| time).min()?;
        Some(if self.is_interrupted() { soonest } else { soonest.saturating_sub(now) })
    }

    /// Each MU in work and the time left on it at `now`, in the order they came in.
    pub fn work(&self, now: SimTime) -> Vec<(u32, SimTime)> {
        let stopped = self.is_interrupted();
        self.work.iter().map(|&(mu_id, time)| (mu_id, if stopped { time } else { time.saturating_sub(now) })).collect()
    }
}
