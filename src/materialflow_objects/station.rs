use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType, ExitTicket};
use crate::report::{Capacity, ObjectKind, ObjectState, OccurrenceKind, Interruption, WorkLeft};
use crate::statistics::{MachineState, StatisticsKeeper};
use crate::time::SimTime;
use super::flows::BaseObject;
use crate::materialflow_objects::OtherObjects;
use super::interruptions::{Interruptible, Interruptions};
use crate::routing::{Arrival, PlanCounts};
use crate::flows::{
	DestinationId, NO_DESTINATION, EventInterface, FailureProfile, MaterialFlow, MoveableUnit, MuKindId, ProcessState, SuccessorContainer, Distributing, Waiting, list_blocked, relist_blocked, waiting_ids, retries_for_blocked, retry_move_to_successor, try_to_move_to_successor, try_to_reserve_successor
};

/// When a Station's work ends, or ended, or how much is left of it. One field for all three, since
/// a Station is only ever in one of them, and a Station is the largest object: every object in a
/// run takes its size, so 16 more bytes cost the 6,006-object benchmark about 4% on a 12 MB cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finish {
	/// Not working, and no finished MU waiting.
	Unknown,
	/// Working, done at this time.
	At(SimTime),
	/// Stopped mid-work, with this much work left.
	Interrupted(SimTime),
	/// Holding a finished MU, ready to leave since this time, when its work finished. An
	/// interruption doesn't change it, so the Station keeps its place in line (spec issue 122).
	ReadySince(SimTime),
}

/// A Station's load and unload times (ADR 0034), boxed, so a Station without them stays the size
/// it was and pays one check at each entry and finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Handling {
	pub load: SimTime,
	pub unload: SimTime,
	/// The work the MU being loaded gets once it is in, decided as it entered.
	work: SimTime,
	/// The successor that reserved a place for the MU being unloaded.
	to: u32,
}

impl Handling {
	pub fn new(load: SimTime, unload: SimTime) -> Handling {
		Handling { load, unload, work: SimTime::ZERO, to: 0 }
	}
}

#[derive(Clone)]
pub struct SingleStation {
	pub base: BaseObject,
	pub proc_time: SimTime,
	/// The process time in the default state. Reset returns `proc_time` to it.
	pub configured_proc_time: SimTime,
	finish: Finish,
	pub stop_count: u32,
	/// Its failures and pauses (ADR 0020).
	pub interruptions: Interruptions,
	/// The id of the MU it holds in its default state, a starting MU. An id rather than the MU,
	/// which made room for its handling times (ADR 0034): every object takes the largest's size.
	pub starting_content: Option<u32>,
	pub content: Option<MoveableUnit>,
	pub succ: Vec<u32>,
	pub succ_pointer: usize,
	/// How it picks the successor for its MU. Set by the run, which ranks the successors.
	pub distribution: Distributing,
	pub blockedlist: Vec<Waiting>,
	pub entrancelocked: bool,
	pub state: ProcessState,
	pub statistics: StatisticsKeeper,
	/// Where MUs go before carrying on with their plan, set on each as it enters (ADR 0026), or
	/// `NO_DESTINATION`.
	pub detour: DestinationId,
	/// MUs worked on for their plan and off it, since statistics began.
	plan: PlanCounts,
	/// Its load and unload times, if it has either (ADR 0034).
	handling: Option<Box<Handling>>,
}

impl SingleStation {
	/// `content` is the station's starting MU: part of its default state, worked on from Init.
	pub fn new(
		object_id: u32,
		proc_time: SimTime,
		failure_profile: FailureProfile,
		content: Option<MoveableUnit>,
		succ: Vec<u32>,
	) -> SingleStation {
		SingleStation {
			base: BaseObject { object_id, random_seed: 0 },
			proc_time,
			configured_proc_time: proc_time,
			finish: Finish::Unknown,
			stop_count: 0,
			interruptions: Interruptions::new(Some(failure_profile)),
			starting_content: content.as_ref().map(|mu| mu.id),
			content,
			succ,
			succ_pointer: 0,
			distribution: Distributing::RoundRobin,
			blockedlist: Vec::new(),
			entrancelocked: false,
			state: ProcessState::Idle,
			statistics: StatisticsKeeper::new(1),
			detour: NO_DESTINATION,
			plan: PlanCounts::default(),
			handling: None,
		}
	}
	/// Gives it a load time and an unload time (ADR 0034). Both 0 is a Station without them.
	pub fn set_handling(&mut self, load: SimTime, unload: SimTime) {
		self.handling = (load > SimTime::ZERO || unload > SimTime::ZERO).then(|| Box::new(Handling::new(load, unload)));
	}
	/// Its load and unload times, 0 without them.
	pub fn handling_times(&self) -> (SimTime, SimTime) {
		self.handling.as_ref().map_or((SimTime::ZERO, SimTime::ZERO), |handling| (handling.load, handling.unload))
	}
	fn unload_time(&self) -> SimTime {
		self.handling.as_ref().map_or(SimTime::ZERO, |handling| handling.unload)
	}
	fn exit_event(&self, mu_id: u32, after: SimTime) -> EventTemplate {
		EventTemplate {
			eventtype: EventType::MUExit(ExitTicket { mu_id, stop_count: self.stop_count }),
			exec_time: after,
			object_id: self.base.object_id,
		}
	}
	/// An exit is stale if the station has been stopped since it was scheduled,
	/// because resuming schedules a new exit for the moved completion time.
	fn is_stale_exit(&self, ticket: ExitTicket) -> bool {
		ticket.stop_count != self.stop_count
			|| self.content.as_ref().is_some_and(|mu| mu.id != ticket.mu_id)
	}
	/// Begins `duration` of work on the MU now in the station and returns the exit for its
	/// completion time.
	fn start_work(&mut self, mu_id: u32, duration: SimTime, context: &mut EventContext) -> EventTemplate {
		self.finish = Finish::At(context.time + duration);
		self.entrancelocked = true;
		self.state = ProcessState::Processing;
		context.record(OccurrenceKind::WorkStarted { mu_id, at: self.base.object_id, duration });
		self.exit_event(mu_id, duration)
	}
	/// Begins loading the MU now in the station, if it has a load time, and returns the exit for its
	/// end, when its work begins (ADR 0034); otherwise begins its work.
	#[cold]
	#[inline(never)]
	fn load_or_work(&mut self, mu_id: u32, work: SimTime, context: &mut EventContext) -> EventTemplate {
		let handling = self.handling.as_deref_mut().expect("a Station with handling times");
		if handling.load == SimTime::ZERO {
			return self.start_work(mu_id, work, context);
		}
		handling.work = work;
		let load = handling.load;
		self.finish = Finish::At(context.time + load);
		self.entrancelocked = true;
		self.state = ProcessState::Loading;
		context.record(OccurrenceKind::Handling { mu_id, at: self.base.object_id, loading: true, duration: load });
		self.exit_event(mu_id, load)
	}
	/// Schedules what it does through `context`, in the order the queue's ties need.
	fn handle_event(
		&mut self,
		context: &mut EventContext,
		eventtype: &EventType,
		others: &mut OtherObjects<'_>,
	) -> Result<(), RunTimeError> {
		match eventtype {
			&EventType::MUExit(ticket) => {
				// One check of a pointer for a Station without handling times (ADR 0034).
				if self.handling.is_some() && matches!(self.state, ProcessState::Loading | ProcessState::Unloading) {
					return self.handled(ticket, context, others);
				}
				if self.is_interrupted() || self.is_stale_exit(ticket) {
					return Ok(());
				}
				self.finish = Finish::ReadySince(context.time);
				if let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) {
					context.record(OccurrenceKind::WorkFinished { mu_id, at: self.base.object_id });
				}
				self.pass_on(context, others)
			}
			// User code answered where its finished MU goes (ADR 0029).
			EventType::Decided => {
				if self.is_interrupted() || !matches!(self.finish, Finish::ReadySince(_)) {
					return Ok(());
				}
				self.pass_on(context, others)
			}
			&EventType::BlockedRetry { from } => {
				// An empty station can still get a retry already queued when its MU left. It
				// has nothing to move, so it must not list itself as waiting.
				if self.content.is_none() {
					return Ok(());
				}
				// Interrupted with a finished MU, it can't take the room now, but it keeps its
				// place in the line, as if refused (spec issue 122).
				if let (true, Finish::ReadySince(since)) = (self.is_interrupted(), self.finish) {
					others.get_mut(from).add_blocked(self.base.object_id, since, true);
					return Ok(());
				}
				if !self.is_exit_allowed() {
					return Ok(());
				}
				if self.unload_time() > SimTime::ZERO {
					return self.unload(context, others, Some(from));
				}
				match retry_move_to_successor(self, context, others, from).map_err(|_| RunTimeError {})? {
					Some(entered) if self.content.is_none() => {
						self.entrancelocked = false;
						self.set_state(ProcessState::Idle, context);
						self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {})?;
						context.schedule(entered);
					}
					Some(entered) => context.schedule(entered),
					None if self.content.is_none() => {
						self.entrancelocked = false;
						self.set_state(ProcessState::Idle, context);
						self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {})?;
					}
					None if self.awaits_code() => {}
					None => self.set_state(ProcessState::Blocked, context),
				}
				Ok(())
			}
			_ => self.handle_interruption(eventtype, context, others).unwrap_or(Err(RunTimeError {})),
		}
	}
	/// Offers its finished MU to its successors: it moves on, or the Station is blocked.
	fn pass_on(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		if self.handling.as_ref().is_some_and(|handling| handling.unload > SimTime::ZERO) {
			return self.unload(context, others, None);
		}
		match try_to_move_to_successor(self, context, others).map_err(|_| RunTimeError {})? {
			Some(entered) => {
				self.entrancelocked = false;
				self.set_state(ProcessState::Idle, context);
				// The retries to those waiting go first, then the successor's own event.
				self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {})?;
				context.schedule(entered);
			}
			None if self.content.is_none() => {
				self.entrancelocked = false;
				self.set_state(ProcessState::Idle, context);
				self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {})?;
			}
			// User code is asked where it goes, and answers at this instant (ADR 0029).
			None if self.awaits_code() => {}
			None => {
				self.set_state(ProcessState::Blocked, context);
				self.entrancelocked = true;
			}
		}
		Ok(())
	}
	/// Loading or unloading is over (ADR 0034): work begins, or the MU goes to the successor that
	/// reserved a place for it. A transfer once begun always finishes, even while the Station is
	/// interrupted; loading waits.
	#[cold]
	#[inline(never)]
	fn handled(&mut self, ticket: ExitTicket, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		if self.is_stale_exit(ticket) || !matches!(self.state, ProcessState::Loading | ProcessState::Unloading) {
			return Ok(());
		}
		if self.state == ProcessState::Unloading {
			return self.unloaded(context, others);
		}
		if self.is_interrupted() {
			return Ok(());
		}
		let work = self.handling.as_ref().map_or(SimTime::ZERO, |handling| handling.work);
		if let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) {
			let exit = self.start_work(mu_id, work, context);
			context.schedule(exit);
		}
		Ok(())
	}
	/// Offers its finished MU to its successors, or only to `only` answering its retry, for
	/// unloading: the one that takes it reserves a place and is receiving it while the Station
	/// unloads it, for its unload time; otherwise the Station is blocked (ADR 0034).
	#[cold]
	#[inline(never)]
	fn unload(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>, only: Option<u32>) -> Result<(), RunTimeError> {
		let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) else {
			self.entrancelocked = false;
			self.set_state(ProcessState::Idle, context);
			return self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {});
		};
		match try_to_reserve_successor(self, context, others, mu_id, only) {
			Some(to) => {
				let handling = self.handling.as_deref_mut().expect("a Station unloading has handling times");
				handling.to = to;
				let unload = handling.unload;
				self.set_state(ProcessState::Unloading, context);
				self.entrancelocked = true;
				self.finish = Finish::At(context.time + unload);
				context.record(OccurrenceKind::Handling { mu_id, at: self.base.object_id, loading: false, duration: unload });
				context.schedule(self.exit_event(mu_id, unload));
			}
			None if self.awaits_code() => {}
			None => {
				self.set_state(ProcessState::Blocked, context);
				self.entrancelocked = true;
			}
		}
		Ok(())
	}
	/// Its unload time is over: the MU goes to the successor that reserved a place for it.
	#[cold]
	#[inline(never)]
	fn unloaded(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		let to = self.handling.as_ref().expect("a Station unloading has handling times").to;
		let mu = self.content.take().expect("a Station unloading holds its MU");
		let from = self.base.object_id;
		self.finish = Finish::Unknown;
		self.statistics.count_mu_out();
		context.moved(&mu, from, to);
		others.get_mut(to).arriving(from, false);
		let entered = if context.decides_times() {
			crate::flows::enter_deciding_time_from(self, others, to, mu, context)
		} else {
			others.get_mut(to).enter(mu, context)
		};
		let entered = entered.map_err(|_| RunTimeError {})?;
		self.entrancelocked = false;
		self.set_state(ProcessState::Idle, context);
		self.notify_blocked_predecessors(context).map_err(|_| RunTimeError {})?;
		if let Some(entered) = entered {
			context.schedule(entered);
		}
		Ok(())
	}
	/// Whether user code has yet to answer where its MU goes.
	fn awaits_code(&self) -> bool {
		self.distribution.awaits(self.content.as_ref().map(|mu| mu.id))
	}
	/// Takes the MU out for user code (ADR 0029), whatever it is doing: work on it stops, and the
	/// exit queued for it is stale.
	pub(crate) fn take_out(&mut self, mu_id: u32, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<MoveableUnit, crate::hooks::Refusal> {
		if self.content.as_ref().map(|mu| mu.id) != Some(mu_id) {
			return Err(crate::hooks::Refusal::new(format!("object {} doesn't hold MU {mu_id}", self.base.object_id)));
		}
		if self.state == ProcessState::Unloading {
			return Err(crate::hooks::Refusal::new(format!("object {} is handing MU {mu_id} over", self.base.object_id)));
		}
		let mu = self.content.take().expect("checked above");
		if matches!(self.finish, Finish::At(_) | Finish::Interrupted(_)) {
			self.stop_count += 1;
		}
		self.finish = Finish::Unknown;
		for &successor in &self.succ {
			others.get_mut(successor).relist_blocked(self.base.object_id, None);
		}
		self.statistics.count_mu_out();
		self.entrancelocked = false;
		self.set_state(ProcessState::Idle, context);
		retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
		self.update_statistics(context.time);
		Ok(mu)
	}
	/// Gives the MU in work this much work left from now, for user code (ADR 0029).
	pub(crate) fn set_work_time(&mut self, mu_id: u32, work: SimTime, context: &mut EventContext) -> Result<(), crate::hooks::Refusal> {
		if self.content.as_ref().map(|mu| mu.id) != Some(mu_id) {
			return Err(crate::hooks::Refusal::new(format!("object {} doesn't hold MU {mu_id}", self.base.object_id)));
		}
		if matches!(self.state, ProcessState::Loading | ProcessState::Unloading) {
			return Err(crate::hooks::Refusal::new(format!("MU {mu_id} isn't in work at object {}", self.base.object_id)));
		}
		match self.finish {
			Finish::At(_) => {
				self.stop_count += 1;
				let exit = self.start_work(mu_id, work, context);
				context.schedule(exit);
				Ok(())
			}
			Finish::Interrupted(_) => {
				self.finish = Finish::Interrupted(work);
				Ok(())
			}
			_ => Err(crate::hooks::Refusal::new(format!("MU {mu_id} isn't in work at object {}", self.base.object_id))),
		}
	}
	/// The first interruption of a stop freezes the work, so time spent stopped counts once
	/// however many overlap.
	fn freeze_work(&mut self, context: &mut EventContext) {
		// Only work in progress freezes: a finished MU whose successor user code is choosing has
		// none.
		if let (ProcessState::Processing | ProcessState::Loading, Finish::At(completion)) = (&self.state, self.finish) {
			self.finish = Finish::Interrupted(completion.saturating_sub(context.time));
			self.stop_count += 1;
		}
	}
	/// The last interruption has ended, so the station picks up from where it was stopped.
	fn resume(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		if matches!(self.state, ProcessState::Receiving | ProcessState::Unloading) {
			// Still receiving or unloading: the MU arrives in its own time, whatever happened
			// meanwhile.
			return Ok(());
		}
		if let Finish::Interrupted(remain) = self.finish {
			// Resume interrupted loading or processing
			self.finish = Finish::At(context.time + remain);
			if self.state != ProcessState::Loading {
				self.state = ProcessState::Processing;
			}
			if let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) {
				context.schedule(self.exit_event(mu_id, remain));
			}
		} else if self.content.is_some() && self.unload_time() > SimTime::ZERO {
			self.unload(context, others, None)?;
		} else if self.content.is_some() {
			// Blocked when the stop began (MU done, waiting to exit): retry the move. Its MU has
			// been ready to leave since its work finished, so it keeps its place in every line it
			// was in, and joins any other by that time too.
			match try_to_move_to_successor(self, context, others).map_err(|_| RunTimeError {})? {
				Some(entered) => {
					self.entrancelocked = false;
					self.set_state(ProcessState::Idle, context);
					// Here the successor's event goes first, then the retries.
					context.schedule(entered);
					let _ = self.notify_blocked_predecessors(context);
				}
				None if self.content.is_none() => {
					self.entrancelocked = false;
					self.set_state(ProcessState::Idle, context);
					let _ = self.notify_blocked_predecessors(context);
				}
				None if self.awaits_code() => {}
				None => self.set_state(ProcessState::Blocked, context),
			}
		} else {
			// Idle when the stop began: notify predecessors we're available again
			self.set_state(ProcessState::Idle, context);
			let _ = self.notify_blocked_predecessors(context);
		}
		Ok(())
	}
	pub fn is_interrupted(&self) -> bool {
		self.interruptions.is_interrupted()
	}
	pub fn is_paused(&self) -> bool {
		self.interruptions.is_active(Interruption::Paused)
	}
	/// Takes the MU in and starts work on it: for its plan step's own time, or else `decided`, the
	/// time its time rules gave it (ADR 0030), or else its own. Inlined, so taking an MU in
	/// without time rules is what it was before them.
	#[inline(always)]
	pub(crate) fn take_in(&mut self, mut mu: MoveableUnit, arrival: Arrival, decided: Option<SimTime>, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		log::info!("MU {} entered SingleStation {}", mu.id, self.base.object_id);
		let mu_id = mu.id;
		self.plan.count(arrival);
		if self.detour != NO_DESTINATION {
			mu.detour = self.detour;
		}
		self.content = Some(mu);
		self.statistics.count_mu_in();
		let work = arrival.process_time(decided.unwrap_or(self.proc_time));
		let exit = if self.handling.is_some() { self.load_or_work(mu_id, work, context) } else { self.start_work(mu_id, work, context) };
		// An MU it was receiving arrives even while it is interrupted, and waits with its work
		// frozen until the interruption ends. The exit just scheduled is then stale.
		if self.is_interrupted() {
			self.freeze_work(context);
		}
		self.update_statistics(context.time);
		Ok(Some(exit))
	}
	/// Tells the statistics what the station ended up doing. Inlined: PR 135's changes made the
	/// compiler call it, from every event and entry, which cost the demo 1.8% of its instructions
	/// (issue 204).
	#[inline(always)]
	fn update_statistics(&mut self, now: SimTime) {
		let state = MachineState::of(self.interruptions.most_serious(), &self.state);
		self.statistics.observe(now, state, self.content.is_some() as u64);
	}
	/// Changes the process state, reporting when blocking begins or ends.
	fn set_state(&mut self, state: ProcessState, context: &mut EventContext) {
		let object_id = self.base.object_id;
		match (self.state == ProcessState::Blocked, state == ProcessState::Blocked) {
			(false, true) => context.record(OccurrenceKind::Blocked { object_id }),
			(true, false) => context.record(OccurrenceKind::Unblocked { object_id }),
			_ => {}
		}
		self.state = state;
	}
}

impl MaterialFlow for SingleStation {
	fn is_entrance_allowed(&self) -> bool {
		if self.entrancelocked {
			return false;
		}
		match self.state {
			ProcessState::Idle => !self.is_interrupted(),
			ProcessState::Processing | ProcessState::Blocked | ProcessState::Receiving | ProcessState::Loading | ProcessState::Unloading => false,
		}
	}
	fn is_exit_allowed(&self) -> bool {
		match self.state {
			// Idle: allow exit when not interrupted
			ProcessState::Idle => !self.is_interrupted(),
			// Processing: actively working on an MU, do not allow exit
			ProcessState::Processing => false,
			// Blocked: allow exit when not interrupted
			ProcessState::Blocked => !self.is_interrupted(),
			// Receiving, loading or unloading: it has nothing to pass on now
			ProcessState::Receiving | ProcessState::Loading | ProcessState::Unloading => false,
		}
	}
	#[inline]
	fn process_mu_entrance(&mut self, mu: MoveableUnit, arrival: Arrival, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		self.take_in(mu, arrival, None, context)
	}
	fn reserve(&mut self, mu_id: u32, context: &mut EventContext) {
		self.entrancelocked = true;
		self.set_state(ProcessState::Receiving, context);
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

impl EventInterface for SingleStation {
	fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> {
		let mut events: Vec<EventTemplate> = self.interruptions.first_failure(self.base.object_id).into_iter().collect();
		if let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) {
			self.statistics.count_mu_in();
			events.push(self.start_work(mu_id, self.proc_time, context));
		}
		self.update_statistics(context.time);
		Ok(events)
	}
	fn execute_event(
		&mut self,
		context: &mut EventContext,
		eventtype: &EventType,
		others: &mut OtherObjects<'_>,
	) -> Result<(), RunTimeError> {
		let outcome = self.handle_event(context, eventtype, others);
		self.update_statistics(context.time);
		outcome
	}
	fn reset(&mut self) {
		self.proc_time = self.configured_proc_time;
		self.content = self.starting_content.map(MoveableUnit::starting);
		self.finish = Finish::Unknown;
		self.stop_count = 0;
		self.succ_pointer = 0;
		self.blockedlist.clear();
		self.entrancelocked = false;
		self.state = ProcessState::Idle;
		self.interruptions.reset();
		self.statistics.reset();
		self.plan = PlanCounts::default();
		if let Some(handling) = self.handling.as_deref_mut() {
			*handling = Handling::new(handling.load, handling.unload);
		}
	}
	fn clear_statistics(&mut self, now: SimTime) {
		self.interruptions.clear_statistics(now, &self.statistics);
		self.statistics.clear(now);
		self.plan = PlanCounts::default();
	}
	fn report(&self, now: SimTime) -> ObjectState {
		let remaining = match self.finish {
			// Loading and unloading aren't work.
			_ if matches!(self.state, ProcessState::Loading | ProcessState::Unloading) => None,
			Finish::Interrupted(left) => Some(left),
			Finish::At(completion) => Some(completion.saturating_sub(now)),
			_ => None,
		};
		ObjectState {
			id: self.base.object_id,
			kind: ObjectKind::Station,
			contents: self.content.iter().map(|mu| mu.id).collect(),
			content_kinds: self.content.iter().map(|mu| mu.kind()).collect(),
			process: self.state.clone(),
			interrupted: self.interruptions.most_serious(),
			interruptions: self.interruptions.list(),
			failure_profiles: self.interruptions.profile_states(now, &self.statistics),
			remaining,
			work: self.content.iter().zip(remaining).map(|(mu, left)| WorkLeft { mu_id: mu.id, left }).collect(),
			blocked_predecessors: waiting_ids(&self.blockedlist),
			successors: self.succ.clone(),
			capacity: Capacity::Limited(self.statistics.capacity()),
			process_time: Some(self.proc_time),
			configured_process_time: Some(self.configured_proc_time),
			statistics: self.statistics.read(now),
			plan: Some(self.plan),
			fill: None,
			belt: None,
			positions: Vec::new(),
			cross: None,
			table: None,
		}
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
impl Interruptible for SingleStation {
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
impl SuccessorContainer for SingleStation {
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
		self.content = None;
		self.entrancelocked = false;
		self.state = ProcessState::Idle;
	}
	fn take_content(&mut self, _now: SimTime) -> Option<MoveableUnit> {
		self.content.take()
	}
	fn offered_since(&self, _now: SimTime) -> Option<SimTime> {
		// A Station offers its MU only once the work on it is finished.
		self.content.as_ref().map(|_| match self.finish {
			Finish::ReadySince(since) => since,
			_ => SimTime::ZERO,
		})
	}
	fn offered_kind(&self, _now: SimTime) -> Option<MuKindId> {
		self.content.as_ref().map(|mu| mu.kind())
	}
	fn offered_mu(&self, _now: SimTime) -> Option<&MoveableUnit> {
		self.content.as_ref()
	}
	fn statistics_mut(&mut self) -> &mut StatisticsKeeper {
		&mut self.statistics
	}
	fn statistics_and_kind(&self) -> (&StatisticsKeeper, crate::ObjectKind) {
		(&self.statistics, crate::ObjectKind::Station)
	}
}
