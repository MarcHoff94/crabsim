//! A Station with a capacity above 1: one machine working on several MUs at once (ADR 0001). A
//! Station of capacity 1 is a `SingleStation`, which stays the cheaper path, so a model without
//! capacity runs exactly as it did. Both report as a Station.

use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType, ExitTicket};
use crate::flows::{
	list_blocked, passes_on_after_hold, relist_blocked, retries_for_blocked, retry_move_to_successor, try_to_move_to_successor, waiting_ids, BaseObject, Distributing,
	EventInterface, FailureProfile, MaterialFlow, MoveableUnit, ProcessState, SuccessorContainer, Waiting,
};
use super::interruptions::{Interruptible, Interruptions};
use crate::materialflow_objects::OtherObjects;
use crate::report::{Capacity, ObjectKind, ObjectState, OccurrenceKind, TableFigures, TableState, WorkLeft};
use crate::statistics::{MachineState, StatisticsKeeper};
use crate::routing::{Arrival, PlanCounts};
use crate::flows::{DestinationId, NO_DESTINATION};
use crate::time::SimTime;

/// When a Station with capacity begins work on its MUs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartMode {
	/// Each MU starts on entry, with its own process time.
	#[default]
	Individual,
	/// Work begins when the Station is full, and its entrance stays closed until it is
	/// completely empty.
	Batch,
}

/// Where one MU in a Station is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
	/// Waiting for a batch to fill.
	Waiting,
	/// In work, done at this time.
	At(SimTime),
	/// In work, stopped with this much left.
	Interrupted(SimTime),
	/// Finished, ready to leave since this time, when its work finished. An interruption doesn't
	/// change it, so the Station keeps its place in line (spec issue 122).
	ReadySince(SimTime),
}

#[derive(Debug, Clone)]
struct Place {
	mu: MoveableUnit,
	work: Work,
	/// Its work plan step's process time, if it was worked on for one with a time of its own
	/// (ADR 0026), or else the time the Station's time rules gave it at entry (ADR 0030).
	/// Otherwise the Station's process time when its work starts.
	step_time: Option<SimTime>,
	/// On an Indexing table, the place it is on, counted from 0, and how often the table has
	/// indexed since it was loaded (ADR 0034). 0 on any other Station.
	position: u16,
	steps: u16,
}

/// What makes a Station with capacity an Indexing table (ADR 0034): its places, each with its own
/// process time, moving on together, MUs loaded at one place and unloaded at another. It indexes
/// once every place's work is done, its unload place is empty and its load place filled, or with
/// the load place empty if no MU came, a gap going round. An empty table waits for an MU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexing {
	/// Each place's process time, from place 1; 0 for a place that only carries.
	pub times: Box<[SimTime]>,
	/// Counted from 0.
	pub load: u16,
	pub unload: u16,
	pub index_time: SimTime,
	phase: Phase,
	/// A check whether it can index is queued at the current time.
	check_queued: bool,
	/// When it last finished indexing since statistics began, where its next cycle is counted from,
	/// and when its indexing now began.
	last_indexed: Option<SimTime>,
	began: SimTime,
	figures: TableFigures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
	Dwelling,
	/// Indexing, done at this time.
	Indexing(SimTime),
	/// Indexing, stopped with this much left.
	Stopped(SimTime),
}

/// The MU ids of an Indexing table's own exits, which no MU has: checking whether it can index, and
/// indexing done.
const INDEX_CHECK: u32 = u32::MAX - 1;
const INDEXED: u32 = u32::MAX;

impl Indexing {
	pub fn new(times: Vec<SimTime>, load: u16, unload: u16, index_time: SimTime) -> Indexing {
		assert!(!times.is_empty() && usize::from(load) < times.len() && usize::from(unload) < times.len(), "an Indexing table has places, and loads and unloads at one of them");
		Indexing {
			times: times.into_boxed_slice(),
			load,
			unload,
			index_time,
			phase: Phase::Dwelling,
			check_queued: false,
			last_indexed: None,
			began: SimTime::ZERO,
			figures: TableFigures::default(),
		}
	}

	fn places(&self) -> u16 {
		self.times.len() as u16
	}

	/// How often it indexes from loading an MU to unloading it: once round for the same place.
	fn due_after(&self) -> u16 {
		match (self.unload + self.places() - self.load) % self.places() {
			0 => self.places(),
			steps => steps,
		}
	}

	/// Its dwell time, the longest place time, which with the index time is its cycle.
	pub fn dwell_time(&self) -> SimTime {
		self.times.iter().copied().max().unwrap_or(SimTime::ZERO)
	}
}

#[derive(Clone)]
pub struct MultiStation {
	pub base: BaseObject,
	pub proc_time: SimTime,
	/// The process time in the default state. Reset returns `proc_time` to it.
	pub configured_proc_time: SimTime,
	pub start: StartMode,
	/// Its failures and pauses (ADR 0020), whose failure profile is boxed.
	pub interruptions: Interruptions,
	/// The MUs it holds in its default state, in the order they count as entered.
	/// A boxed slice rather than a `Vec`, which kept it smaller than a Buffer once the statistics
	/// kept time loading and unloading (ADR 0034): every object takes the largest's size.
	pub starting_mus: Box<[u32]>,
	/// In the order they came in, which breaks ties between MUs that finished at once.
	places: Vec<Place>,
	/// Bumped by every stop, so an exit scheduled before it is known to be stale.
	stop_count: u32,
	/// A batch is in work or leaving: closed until the Station is empty.
	batch_closed: bool,
	/// A finished MU was refused by every successor, so the Station waits in their lines.
	waiting: bool,
	/// Places reserved for MUs conveyors are handing over, which count as taken (ADR 0023).
	incoming: u16,
	pub succ: Vec<u32>,
	pub succ_pointer: usize,
	pub distribution: Distributing,
	pub blockedlist: Vec<Waiting>,
	pub statistics: StatisticsKeeper,
	/// Where MUs go before carrying on with their plan, set on each as it enters (ADR 0026), or
	/// `NO_DESTINATION`.
	pub detour: DestinationId,
	/// MUs worked on for their plan and off it, since statistics began.
	plan: PlanCounts,
	/// What makes it an Indexing table, if it is one (ADR 0034).
	indexing: Option<Box<Indexing>>,
}

impl MultiStation {
	pub fn new(object_id: u32, proc_time: SimTime, failure_profile: FailureProfile, capacity: u64, start: StartMode) -> MultiStation {
		MultiStation {
			base: BaseObject { object_id, random_seed: 0 },
			proc_time,
			configured_proc_time: proc_time,
			start,
			interruptions: Interruptions::new(Some(failure_profile)),
			starting_mus: Box::default(),
			places: Vec::new(),
			stop_count: 0,
			batch_closed: false,
			waiting: false,
			incoming: 0,
			succ: Vec::new(),
			succ_pointer: 0,
			distribution: Distributing::RoundRobin,
			blockedlist: Vec::new(),
			statistics: StatisticsKeeper::new(capacity),
			detour: NO_DESTINATION,
			plan: PlanCounts::default(),
			indexing: None,
		}
	}

	/// An Indexing table (ADR 0034): a Station with one place for each of `indexing`'s.
	pub fn indexing_table(object_id: u32, failure_profile: FailureProfile, indexing: Indexing) -> MultiStation {
		let mut table = MultiStation::new(object_id, SimTime::ZERO, failure_profile, u64::from(indexing.places()), StartMode::Individual);
		table.indexing = Some(Box::new(indexing));
		table
	}

	/// How many MUs it holds at most, which its statistics keep.
	pub fn capacity(&self) -> u64 {
		self.statistics.capacity()
	}

	/// What makes it an Indexing table, if it is one.
	pub fn indexing(&self) -> Option<&Indexing> {
		self.indexing.as_deref()
	}

	/// Sets the MUs it holds in its default state, by id, in the order they count as entered. More
	/// than its capacity is the caller's mistake: a model file is checked for it.
	pub fn set_starting_mus(&mut self, mus: Vec<u32>) {
		self.places = mus
			.iter()
			.map(|&id| Place { mu: MoveableUnit::starting(id), work: Work::Waiting, step_time: None, position: 0, steps: 0 })
			.collect();
		self.starting_mus = mus.into_boxed_slice();
	}

	pub fn is_interrupted(&self) -> bool {
		self.interruptions.is_interrupted()
	}

	fn held(&self) -> u64 {
		self.places.len() as u64
	}

	fn in_work(&self) -> usize {
		// An Indexing table indexing moves every MU on it.
		if self.indexing.as_ref().is_some_and(|indexing| indexing.phase != Phase::Dwelling) {
			return self.places.len();
		}
		self.places.iter().filter(|place| matches!(place.work, Work::At(_) | Work::Interrupted(_))).count()
	}

	/// Work outranks blocking: blocked only when nothing is in work and a finished MU can't leave.
	fn process_state(&self) -> ProcessState {
		if self.in_work() > 0 {
			ProcessState::Processing
		} else if self.waiting {
			ProcessState::Blocked
		} else if self.incoming > 0 {
			ProcessState::Receiving
		} else {
			ProcessState::Idle
		}
	}

	/// What the statistics count: stopped, then the three parts of busy, partly blocked first.
	fn machine_state(&self) -> MachineState {
		let in_work = self.in_work();
		match self.interruptions.most_serious() {
			None if in_work == 0 => MachineState::of(None, &self.process_state()),
			None if self.waiting => MachineState::BusyPartlyBlocked,
			None if in_work as u64 >= self.capacity() => MachineState::Busy,
			None => MachineState::BusyNotFull,
			stopped => MachineState::of(stopped, &ProcessState::Idle),
		}
	}

	fn exit_event(&self, mu_id: u32, after: SimTime) -> EventTemplate {
		EventTemplate { eventtype: EventType::MUExit(ExitTicket { mu_id, stop_count: self.stop_count }), exec_time: after, object_id: self.base.object_id }
	}

	/// How long the place at `at` is worked on: its step's time, or the Station's own, or on an
	/// Indexing table the time of the place it is on.
	fn duration(&self, at: usize) -> SimTime {
		match &self.indexing {
			Some(indexing) => indexing.times[usize::from(self.places[at].position)],
			None => self.places[at].step_time.unwrap_or(self.proc_time),
		}
	}

	/// Begins work on the place at `at`, and returns its exit.
	fn start_work(&mut self, at: usize, context: &mut EventContext) -> EventTemplate {
		let duration = self.duration(at);
		let place = &mut self.places[at];
		place.work = Work::At(context.time + duration);
		let mu_id = place.mu.id;
		context.record(OccurrenceKind::WorkStarted { mu_id, at: self.base.object_id, duration });
		self.exit_event(mu_id, duration)
	}

	/// With batch start and every place taken, begins work on all of them, returning the first
	/// one's exit. MUs whose work plan steps give them times of their own finish at those times,
	/// each later finish time with an exit of its own, scheduled here.
	fn start_batch_if_full(&mut self, context: &mut EventContext) -> Option<EventTemplate> {
		if self.start != StartMode::Batch || self.held() < self.capacity() || self.batch_closed {
			return None;
		}
		self.batch_closed = true;
		let mut first = None;
		for at in 0..self.places.len() {
			let exit = self.start_work(at, context);
			if first.is_none() {
				first = Some(exit);
			} else if !(0..at).any(|earlier| self.duration(earlier) == exit.exec_time) {
				context.schedule(exit);
			}
		}
		first
	}

	/// Notes whether a finished MU is waiting, reporting the Station's own change into or out of
	/// Blocked, which work outranks.
	fn set_waiting(&mut self, waiting: bool, context: &mut EventContext) {
		let before = self.process_state() == ProcessState::Blocked;
		self.waiting = waiting;
		self.report_blocking(before, context);
	}

	fn report_blocking(&self, was_blocked: bool, context: &mut EventContext) {
		let object_id = self.base.object_id;
		match (was_blocked, self.process_state() == ProcessState::Blocked) {
			(false, true) => context.record(OccurrenceKind::Blocked { object_id }),
			(true, false) => context.record(OccurrenceKind::Unblocked { object_id }),
			_ => {}
		}
	}

	fn handle_event(&mut self, context: &mut EventContext, eventtype: &EventType, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		match *eventtype {
			EventType::MUExit(ExitTicket { mu_id: INDEX_CHECK | INDEXED, .. }) if self.indexing.is_some() => {
				self.table_event(eventtype, context, others)
			}
			EventType::MUExit(ticket) => {
				if self.is_interrupted() || ticket.stop_count != self.stop_count {
					return Ok(());
				}
				let was_blocked = self.process_state() == ProcessState::Blocked;
				let mut finished = false;
				for place in &mut self.places {
					if let Work::At(done) = place.work {
						if done <= context.time {
							place.work = Work::ReadySince(context.time);
							context.record(OccurrenceKind::WorkFinished { mu_id: place.mu.id, at: self.base.object_id });
							finished = true;
						}
					}
				}
				self.report_blocking(was_blocked, context);
				// A Station already waiting in line keeps its place with an earlier MU.
				if !finished || self.waiting {
					return Ok(());
				}
				self.pass_on(context, others, None)
			}
			// User code answered where a finished MU goes (ADR 0029).
			EventType::Decided if self.is_interrupted() => Ok(()),
			EventType::Decided => self.pass_on(context, others, None),
			EventType::BlockedRetry { from } => {
				if !self.waiting {
					return Ok(());
				}
				// Interrupted, it can't take the room now, but keeps its place in the line, as if
				// refused (spec issue 122).
				if self.is_interrupted() {
					if let Some(since) = self.offered_since(context.time) {
						others.get_mut(from).add_blocked(self.base.object_id, since, true);
					}
					return Ok(());
				}
				self.pass_on(context, others, Some(from))
			}
			_ => match self.handle_interruption(eventtype, context, others) {
				Some(outcome) => outcome,
				None => Err(RunTimeError {}),
			},
		}
	}

	/// Passes on finished MUs, earliest finished first, until one is refused: to any successor, or
	/// in answer to a retry only to the one that sent it. Then lets waiting predecessors know if
	/// there is room.
	fn pass_on(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>, only: Option<u32>) -> Result<(), RunTimeError> {
		let mut moved = false;
		let mut refused = false;
		while self.offered().is_some() {
			let held = self.places.len();
			let entered = match only {
				Some(from) => retry_move_to_successor(self, context, others, from),
				None => try_to_move_to_successor(self, context, others),
			}
			.map_err(|_| RunTimeError {})?;
			if self.places.len() == held {
				// User code is asked where it goes, and answers at this instant (ADR 0029): the
				// Station stays as it was until then.
				refused = !(self.distribution.is_code() && self.distribution.awaits(self.offered().map(|at| self.places[at].mu.id))) || self.waiting;
				break;
			}
			moved = true;
			if let Some(entered) = entered {
				context.schedule(entered);
			}
		}
		// Once, at the end, so passing on one MU and having the next refused isn't reported as
		// blocking ending and beginning again at one instant.
		self.set_waiting(refused, context);
		if moved {
			if self.places.is_empty() {
				self.batch_closed = false;
			}
			if self.is_entrance_allowed() {
				retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
			}
		}
		Ok(())
	}

	/// Takes the MU out for user code (ADR 0029), whatever it is doing.
	pub(crate) fn take_out(&mut self, mu_id: u32, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<MoveableUnit, crate::hooks::Refusal> {
		let Some(at) = self.places.iter().position(|place| place.mu.id == mu_id) else {
			return Err(crate::hooks::Refusal::new(format!("object {} doesn't hold MU {mu_id}", self.base.object_id)));
		};
		let offered = self.offered();
		let was_blocked = self.process_state() == ProcessState::Blocked;
		let held_by_code = offered == Some(at) && self.distribution.holds(mu_id);
		let mu = self.places.remove(at).mu;
		self.statistics.count_mu_out();
		if self.waiting && offered == Some(at) {
			// The MU it waited in line with has gone: it waits on by the next finished one, if any.
			let next = self.offered_since(context.time);
			for &successor in &self.succ {
				others.get_mut(successor).relist_blocked(self.base.object_id, next);
			}
			self.waiting = next.is_some();
		}
		if held_by_code {
			passes_on_after_hold(self.base.object_id, self.offered().is_some(), context);
		}
		if self.places.is_empty() {
			self.batch_closed = false;
		}
		self.report_blocking(was_blocked, context);
		if self.is_entrance_allowed() {
			retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
		}
		self.update_statistics(context.time);
		Ok(mu)
	}

	/// Gives the MU this much work from now, or when its batch starts, for user code (ADR 0029).
	pub(crate) fn set_work_time(&mut self, mu_id: u32, work: SimTime, context: &mut EventContext) -> Result<(), crate::hooks::Refusal> {
		let Some(at) = self.places.iter().position(|place| place.mu.id == mu_id) else {
			return Err(crate::hooks::Refusal::new(format!("object {} doesn't hold MU {mu_id}", self.base.object_id)));
		};
		match self.places[at].work {
			Work::At(_) => {
				self.places[at].step_time = Some(work);
				let exit = self.start_work(at, context);
				context.schedule(exit);
			}
			Work::Interrupted(_) => self.places[at].work = Work::Interrupted(work),
			Work::Waiting => self.places[at].step_time = Some(work),
			Work::ReadySince(_) => return Err(crate::hooks::Refusal::new(format!("MU {mu_id} isn't in work at object {}", self.base.object_id))),
		}
		Ok(())
	}

	/// Whether the time code gives for this MU as it enters (ADR 0044) still has work to be the time
	/// of. Never on an Indexing table, whose places have their own times.
	pub(crate) fn awaits_process_time(&self, mu_id: u32) -> bool {
		self.indexing.is_none() && self.places.iter().any(|place| place.mu.id == mu_id && !matches!(place.work, Work::ReadySince(_)))
	}

	/// The finished MU it passes on next: earliest finished first, ties by entry order. On an
	/// Indexing table only the one at its unload place that has gone round to it.
	fn offered(&self) -> Option<usize> {
		if let Some(indexing) = &self.indexing {
			return self.places.iter().position(|place| place.position == indexing.unload && place.steps == indexing.due_after() && matches!(place.work, Work::ReadySince(_)));
		}
		let mut best: Option<(usize, SimTime)> = None;
		for (at, place) in self.places.iter().enumerate() {
			if let Work::ReadySince(since) = place.work {
				if best.is_none_or(|(_, earliest)| since < earliest) {
					best = Some((at, since));
				}
			}
		}
		best.map(|(at, _)| at)
	}

	/// The first interruption of a stop freezes the work, of every MU in work at once.
	fn freeze_work(&mut self, context: &mut EventContext) {
		let mut froze = false;
		if let Some(indexing) = self.indexing.as_deref_mut() {
			if let Phase::Indexing(done) = indexing.phase {
				indexing.phase = Phase::Stopped(done.saturating_sub(context.time));
				froze = true;
			}
		}
		for place in &mut self.places {
			if let Work::At(done) = place.work {
				place.work = Work::Interrupted(done.saturating_sub(context.time));
				froze = true;
			}
		}
		if froze {
			self.stop_count += 1;
		}
	}

	/// The last interruption has ended: work resumes where it stopped, finished MUs are ready to
	/// leave again from now, and waiting predecessors hear of any room.
	fn resume(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		let mut exits: Vec<(SimTime, u32)> = Vec::new();
		let mut finished = false;
		for place in &mut self.places {
			match place.work {
				Work::Interrupted(left) => {
					place.work = Work::At(context.time + left);
					if !exits.iter().any(|&(time, _)| time == left) {
						exits.push((left, place.mu.id));
					}
				}
				// Ready to leave since its work finished, which the stop doesn't change.
				Work::ReadySince(_) => finished = true,
				Work::At(_) | Work::Waiting => {}
			}
		}
		for (left, mu_id) in exits {
			context.schedule(self.exit_event(mu_id, left));
		}
		if let Some(indexing) = self.indexing.as_deref_mut() {
			if let Phase::Stopped(left) = indexing.phase {
				indexing.phase = Phase::Indexing(context.time + left);
				context.schedule(self.exit_event(INDEXED, left));
			}
		}
		if finished {
			// An interrupted Station released nothing, so it tries afresh, as a SingleStation does,
			// keeping its place wherever it is listed.
			self.pass_on(context, others, None)?;
		} else if self.is_entrance_allowed() {
			retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
		}
		Ok(())
	}

	fn update_statistics(&mut self, now: SimTime) {
		let state = self.machine_state();
		self.statistics.observe(now, state, self.held());
	}
}

impl MultiStation {
	/// Loads the MU at an Indexing table's load place, where it is worked on for that place's time
	/// (ADR 0034). A work plan step's or the time rules' own time doesn't apply: each place has
	/// its own.
	#[cold]
	#[inline(never)]
	fn load_table(&mut self, mut mu: MoveableUnit, arrival: Arrival, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		let was_blocked = self.process_state() == ProcessState::Blocked;
		self.incoming = self.incoming.saturating_sub(1);
		self.plan.count(arrival);
		if self.detour != NO_DESTINATION {
			mu.detour = self.detour;
		}
		let load = self.indexing.as_ref().map_or(0, |indexing| indexing.load);
		self.places.push(Place { mu, work: Work::Waiting, step_time: None, position: load, steps: 0 });
		self.statistics.count_mu_in();
		let exit = self.start_work(self.places.len() - 1, context);
		if self.is_interrupted() {
			self.freeze_work(context);
		}
		self.report_blocking(was_blocked, context);
		self.consider_indexing(context);
		self.update_statistics(context.time);
		Ok(Some(exit))
	}

	/// Whether an Indexing table could index now, but for an MU still to come to its load place:
	/// not stopped, holding an MU, every place's work done, none reserved, and its unload place
	/// empty of an MU that has gone round to it.
	fn could_index(&self) -> bool {
		let Some(indexing) = &self.indexing else { return false };
		indexing.phase == Phase::Dwelling
			&& !self.is_interrupted()
			&& !self.places.is_empty()
			&& self.incoming == 0
			&& self.places.iter().all(|place| matches!(place.work, Work::ReadySince(_)))
			&& !self.places.iter().any(|place| place.position == indexing.unload && place.steps == indexing.due_after())
	}

	/// Queues a check whether an Indexing table can index, once it could: as an ordinary event at
	/// this time, so the retries to predecessors waiting for its load place, which go before
	/// ordinary events, have come first.
	fn consider_indexing(&mut self, context: &mut EventContext) {
		if !self.could_index() {
			return;
		}
		let Some(indexing) = self.indexing.as_deref_mut() else { return };
		if !indexing.check_queued {
			indexing.check_queued = true;
			context.schedule(self.exit_event(INDEX_CHECK, SimTime::ZERO));
		}
	}

	/// An Indexing table's own events: the check whether it can index, which it does even with its
	/// load place empty, since no MU came for it, and indexing done, when every MU moves on a place
	/// and its work there begins.
	#[cold]
	#[inline(never)]
	fn table_event(&mut self, eventtype: &EventType, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		let EventType::MUExit(ticket) = *eventtype else { return Ok(()) };
		let object_id = self.base.object_id;
		if ticket.mu_id == INDEX_CHECK {
			if let Some(indexing) = self.indexing.as_deref_mut() {
				indexing.check_queued = false;
			}
			if !self.could_index() {
				return Ok(());
			}
			let indexing = self.indexing.as_deref_mut().expect("an Indexing table");
			let duration = indexing.index_time;
			indexing.phase = Phase::Indexing(context.time + duration);
			indexing.began = context.time;
			context.record(OccurrenceKind::Indexing { object_id, duration });
			context.schedule(self.exit_event(INDEXED, duration));
			return Ok(());
		}
		if self.is_interrupted() || ticket.stop_count != self.stop_count {
			return Ok(());
		}
		let indexing = self.indexing.as_deref_mut().expect("an Indexing table");
		if !matches!(indexing.phase, Phase::Indexing(_)) {
			return Ok(());
		}
		indexing.phase = Phase::Dwelling;
		// A cycle runs from one indexing's end to the next's, its dwell up to the indexing's start.
		if let Some(last) = indexing.last_indexed {
			indexing.figures.cycles += 1;
			indexing.figures.time_cycling += context.time.saturating_sub(last);
			indexing.figures.time_dwelling += indexing.began.saturating_sub(last);
		}
		indexing.last_indexed = Some(context.time);
		let places = indexing.places();
		for place in &mut self.places {
			place.position = (place.position + 1) % places;
			place.steps = place.steps.saturating_add(1);
		}
		context.record(OccurrenceKind::Indexed { object_id });
		// Each MU's work at its new place begins, one exit for each finish time.
		let mut exits: Vec<SimTime> = Vec::new();
		for at in 0..self.places.len() {
			let exit = self.start_work(at, context);
			if !exits.contains(&exit.exec_time) {
				exits.push(exit.exec_time);
				context.schedule(exit);
			}
		}
		if self.is_entrance_allowed() {
			retries_for_blocked(&mut self.blockedlist, object_id, context);
		}
		let _ = others;
		Ok(())
	}
}

impl MaterialFlow for MultiStation {
	fn is_entrance_allowed(&self) -> bool {
		if let Some(indexing) = &self.indexing {
			return !self.is_interrupted()
				&& indexing.phase == Phase::Dwelling
				&& self.incoming == 0
				&& !self.places.iter().any(|place| place.position == indexing.load);
		}
		!self.is_interrupted() && !self.batch_closed && self.held() + u64::from(self.incoming) < self.capacity()
	}
	fn is_exit_allowed(&self) -> bool {
		self.waiting && !self.is_interrupted()
	}
	#[inline]
	fn process_mu_entrance(&mut self, mu: MoveableUnit, arrival: Arrival, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		self.take_in(mu, arrival, None, context)
	}
	fn reserve(&mut self, mu_id: u32, context: &mut EventContext) {
		self.incoming += 1;
		context.record(OccurrenceKind::Reserved { object_id: self.base.object_id, mu_id });
		self.update_statistics(context.time);
	}
	fn add_blocked(&mut self, id_blocked: u32, since: SimTime, answering_retry: bool) {
		list_blocked(&mut self.blockedlist, id_blocked, since, answering_retry);
	}
	fn relist_blocked(&mut self, id_blocked: u32, next: Option<SimTime>) {
		relist_blocked(&mut self.blockedlist, id_blocked, next);
	}
	fn notify_blocked_predecessors(&mut self, context: &mut EventContext) -> Result<(), MaterialflowError> {
		retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
		Ok(())
	}
}

impl MultiStation {
	/// Takes the MU in: for its plan step's own time, or else `decided`, the time its time rules
	/// gave it as it entered (ADR 0030), or else its own as its work starts. Inlined, so taking an
	/// MU in without time rules is what it was before them.
	#[inline(always)]
	pub(crate) fn take_in(&mut self, mut mu: MoveableUnit, arrival: Arrival, decided: Option<SimTime>, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		log::info!("MU {} entered Station {}", mu.id, self.base.object_id);
		if self.indexing.is_some() {
			return self.load_table(mu, arrival, context);
		}
		let was_blocked = self.process_state() == ProcessState::Blocked;
		// An MU it was receiving takes its reserved place.
		self.incoming = self.incoming.saturating_sub(1);
		self.plan.count(arrival);
		if self.detour != NO_DESTINATION {
			mu.detour = self.detour;
		}
		// Its time rules decided as it came in, even for a batch still to fill; a plan step's own
		// time wins over them. Without either, its own time as work starts.
		let step_time = match arrival {
			Arrival::OnPlan(Some(time)) => Some(time),
			_ => decided,
		};
		self.places.push(Place { mu, work: Work::Waiting, step_time, position: 0, steps: 0 });
		self.statistics.count_mu_in();
		let exit = match self.start {
			StartMode::Individual => Some(self.start_work(self.places.len() - 1, context)),
			StartMode::Batch => self.start_batch_if_full(context),
		};
		// An MU it was receiving arrives even while it is interrupted, and its work waits frozen
		// until the interruption ends, the exit just scheduled stale.
		if self.is_interrupted() {
			self.freeze_work(context);
		}
		// Work outranks blocking, so new work ends a Station's blocking.
		self.report_blocking(was_blocked, context);
		self.update_statistics(context.time);
		Ok(exit)
	}
}

impl EventInterface for MultiStation {
	/// Its starting MUs count as entered now. With individual start each begins work, and a full
	/// starting batch begins work, while a part of one waits for the rest.
	fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> {
		let mut events: Vec<EventTemplate> = self.interruptions.first_failure(self.base.object_id).into_iter().collect();
		for _ in &self.places {
			self.statistics.count_mu_in();
		}
		match self.start {
			StartMode::Individual => {
				for at in 0..self.places.len() {
					events.push(self.start_work(at, context));
				}
			}
			StartMode::Batch => events.extend(self.start_batch_if_full(context)),
		}
		self.update_statistics(context.time);
		Ok(events)
	}
	fn execute_event(&mut self, context: &mut EventContext, eventtype: &EventType, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		let outcome = self.handle_event(context, eventtype, others);
		if self.indexing.is_some() {
			self.consider_indexing(context);
		}
		self.update_statistics(context.time);
		outcome
	}
	fn reset(&mut self) {
		self.proc_time = self.configured_proc_time;
		self.set_starting_mus(self.starting_mus.to_vec());
		self.stop_count = 0;
		self.batch_closed = false;
		self.waiting = false;
		self.incoming = 0;
		self.interruptions.reset();
		self.succ_pointer = 0;
		self.blockedlist.clear();
		self.statistics.reset();
		self.plan = PlanCounts::default();
		if let Some(indexing) = self.indexing.as_deref_mut() {
			indexing.phase = Phase::Dwelling;
			indexing.check_queued = false;
			indexing.last_indexed = None;
			indexing.began = SimTime::ZERO;
			indexing.figures = TableFigures::default();
		}
	}
	fn clear_statistics(&mut self, now: SimTime) {
		self.interruptions.clear_statistics(now, &self.statistics);
		self.statistics.clear(now);
		self.plan = PlanCounts::default();
		// Cycles are counted afresh from the next indexing's end, so none straddles the clearing.
		if let Some(indexing) = self.indexing.as_deref_mut() {
			indexing.last_indexed = None;
			indexing.figures = TableFigures::default();
		}
	}
	fn report(&self, now: SimTime) -> ObjectState {
		let work: Vec<WorkLeft> = self
			.places
			.iter()
			.filter_map(|place| match place.work {
				Work::At(done) => Some(WorkLeft { mu_id: place.mu.id, left: done.saturating_sub(now) }),
				Work::Interrupted(left) => Some(WorkLeft { mu_id: place.mu.id, left }),
				_ => None,
			})
			.collect();
		ObjectState {
			id: self.base.object_id,
			kind: ObjectKind::Station,
			contents: self.places.iter().map(|place| place.mu.id).collect(),
			content_kinds: self.places.iter().map(|place| place.mu.kind()).collect(),
			process: self.process_state(),
			interrupted: self.interruptions.most_serious(),
			interruptions: self.interruptions.list(),
			failure_profiles: self.interruptions.profile_states(now, &self.statistics),
			remaining: work.iter().map(|work| work.left).min(),
			work,
			blocked_predecessors: waiting_ids(&self.blockedlist),
			successors: self.succ.clone(),
			capacity: Capacity::Limited(self.capacity()),
			process_time: Some(self.proc_time),
			configured_process_time: Some(self.configured_proc_time),
			statistics: self.statistics.read(now),
			plan: Some(self.plan),
			fill: None,
			belt: None,
			positions: Vec::new(),
			cross: None,
			table: self.indexing.as_ref().map(|indexing| {
				let mut places = vec![None; usize::from(indexing.places())];
				for place in &self.places {
					places[usize::from(place.position)] = Some(place.mu.id);
				}
				Box::new(TableState { places, load_place: indexing.load, unload_place: indexing.unload, indexing: indexing.phase != Phase::Dwelling, figures: indexing.figures })
			}),
			joining: None,
			made: None,
		}
	}
	fn glance(&self) -> crate::materialflow_objects::flows::Glance {
		crate::materialflow_objects::flows::Glance { held: self.places.len(), process: self.process_state(), interrupted: self.interruptions.most_serious() }
	}
	fn held_mu(&self, index: usize) -> Option<&crate::materialflow_objects::flows::MoveableUnit> {
		self.places.get(index).map(|place| &place.mu)
	}
	fn statistics_now(&self, now: SimTime) -> crate::statistics::ObjectStatistics {
		self.statistics.read(now)
	}
	fn get_object_id(&self) -> &u32 {
		&self.base.object_id
	}
	fn set_object_id(&mut self, id: u32) {
		self.base.object_id = id;
	}
	fn set_random_seed(&mut self, seed: u64) {
		self.base.random_seed = seed;
		self.interruptions.reseed(seed);
	}
}

impl Interruptible for MultiStation {
	fn interruption_parts(&mut self) -> (&mut Interruptions, &mut StatisticsKeeper, u32) {
		(&mut self.interruptions, &mut self.statistics, self.base.object_id)
	}
	fn stop_began(&mut self, context: &mut EventContext) {
		self.freeze_work(context);
	}
	fn stop_ended(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		self.resume(context, others)
	}
}

impl SuccessorContainer for MultiStation {
	fn distribution_mut(&mut self) -> &mut Distributing {
		&mut self.distribution
	}
	fn successors(&self) -> &[u32] {
		&self.succ
	}
	fn succ_pointer(&self) -> usize {
		self.succ_pointer
	}
	fn succ_pointer_mut(&mut self) -> &mut usize {
		&mut self.succ_pointer
	}
	fn clear_content_and_idle(&mut self) {
		self.places.clear();
		self.waiting = false;
		self.batch_closed = false;
	}
	fn statistics_mut(&mut self) -> &mut StatisticsKeeper {
		&mut self.statistics
	}
	fn statistics_and_kind(&self) -> (&StatisticsKeeper, crate::ObjectKind) {
		(&self.statistics, crate::ObjectKind::Station)
	}
	fn take_content(&mut self, _now: SimTime) -> Option<MoveableUnit> {
		let at = self.offered()?;
		Some(self.places.remove(at).mu)
	}
	fn offered_since(&self, _now: SimTime) -> Option<SimTime> {
		self.offered().map(|at| match self.places[at].work {
			Work::ReadySince(since) => since,
			_ => SimTime::ZERO,
		})
	}
	fn offered_kind(&self, _now: SimTime) -> Option<crate::flows::MuKindId> {
		self.offered().map(|at| self.places[at].mu.kind())
	}
	fn offered_mu(&self, _now: SimTime) -> Option<&MoveableUnit> {
		self.offered().map(|at| &self.places[at].mu)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::ModelDescription;
	use crate::report::Recording;
	use crate::{demo, ModelObject, SingleStation};

	/// Runs `model` with every occurrence recorded, interrupting Stations 1 and 2 on the way,
	/// and returns what it recorded and its state at the end.
	fn run(model: &ModelDescription, seed: u64) -> (Vec<crate::report::Occurrence>, crate::report::RunState) {
		let mut run = model.build(seed);
		run.set_recording(Recording::ALL);
		let mut occurrences = run.init().unwrap();
		let at = |secs| SimTime::from_secs(secs);
		for (time, event, id) in [
			(at(3_600), EventType::PauseOn, 1),
			(at(3_700), EventType::StopOn, 1),
			(at(3_800), EventType::PauseOff, 1),
			(at(4_000), EventType::StopOff, 1),
			(at(7_000), EventType::PauseOn, 2),
			(at(7_000), EventType::PauseOff, 2),
			(at(9_000), EventType::StopOn, 9),
			(at(12_000), EventType::StopOff, 9),
		] {
			occurrences.extend(run.advance_to(time).map_err(|failure| failure.error).unwrap());
			run.schedule_event(time, event, id).unwrap();
		}
		occurrences.extend(run.advance_to(SimTime::from_secs(5 * 86_400)).map_err(|failure| failure.error).unwrap());
		(occurrences, run.state())
	}

	#[test]
	fn with_capacity_1_it_does_exactly_what_a_single_station_does() {
		let model = demo::model();
		let general = model.with_general_stations();
		assert!(general.build(0).object(1).is_some_and(|object| matches!(object, ModelObject::MultiStation(_))));
		for seed in [0, 7, 123] {
			let (expected_occurrences, expected_state) = run(&model, seed);
			let (occurrences, state) = run(&general, seed);
			assert_eq!(occurrences.len(), expected_occurrences.len(), "seed {seed}");
			assert!(occurrences == expected_occurrences, "seed {seed}: the occurrences differ");
			assert_eq!(state, expected_state, "seed {seed}");
		}
	}

	#[test]
	fn a_station_with_capacity_is_no_larger_than_a_single_station() {
		// Every object in a run takes the size of the largest, so neither kind of Station may grow
		// every object: a Buffer is the largest. A SingleStation keeps its starting MU as an id
		// since it has handling times (ADR 0034), which made it smaller than a Station with
		// capacity.
		assert!(size_of::<MultiStation>() <= size_of::<super::super::Buffer>(), "{} bytes", size_of::<MultiStation>());
		assert!(size_of::<SingleStation>() <= size_of::<super::super::Buffer>(), "{} bytes", size_of::<SingleStation>());
		// 1,280 until a SingleStation's failure profile moved into its boxed `Interruptions`,
		// 1,080 until a Buffer's fill keeper was boxed, and 584 until the statistics kept time
		// receiving from a conveyor (spec issue 133): a Buffer is the largest object. The
		// statistics' time loading and unloading (ADR 0034) took the room of a Buffer's histogram
		// bar width, which its boxed fill keeper holds, and an Indexing table's boxed places the
		// room of a Station with capacity's own copy of its capacity, which its statistics keep.
		assert_eq!(size_of::<ModelObject>(), 592);
	}
}
