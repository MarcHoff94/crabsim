use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType, ExitTicket};
use crate::report::{Capacity, ObjectKind, ObjectState, OccurrenceKind};
use crate::statistics::{MachineState, StatisticsKeeper};
use crate::orders::Next;
use crate::time::SimTime;
use crate::materialflow_objects::OtherObjects;
use crate::flows::{
	EventInterface, MaterialFlow, MoveableUnit, MuKindId, ProcessState, SuccessorContainer, Distributing, retry_move_to_successor, try_to_move_to_successor,
};
use super::flows::{BaseObject, FailureProfile};
use super::interruptions::{Interruptible, Interruptions};

pub fn handle_source_mu_exit(
	source: &mut Source,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
) -> Result<(), RunTimeError> {
	// Its interval has ended, so its MU is ready to leave from now.
	source.ready_since = context.time;
	source.pass_on(context, others)
}

impl Source {
	/// Offers its MU to its successors, and starts the next interval once it has gone: its next
	/// MU's exit is scheduled before the successor's event.
	fn pass_on(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		let moved = try_to_move_to_successor(self, context, others).map_err(|_| RunTimeError {})?;
		if self.content.is_none() {
			// It has no MU now, so the only refusal is its limit reached (ADR 0036), or no order.
			if let Ok(next_mu_event) = self.create_mu(context) {
				context.schedule(next_mu_event);
			}
		} else if moved.is_none()
			&& !self
				.distribution
				.awaits(self.content.as_ref().map(|mu| mu.id))
		{
			self.become_blocked(context);
		}
		if let Some(entered) = moved {
			context.schedule(entered);
		}
		Ok(())
	}
}

#[derive(Clone)]
pub struct Source {
	pub base: BaseObject,
	pub content: Option<MoveableUnit>,
	pub proc_time: SimTime,
	pub completion_time: Option<SimTime>,
	/// When its MU's interval ended. Read only while that MU waits to leave.
	ready_since: SimTime,
	pub succ: Vec<u32>,
	pub succ_pointer: usize,
	/// How it picks the successor for its MU. Set by the run, which ranks the successors.
	pub distribution: Distributing,
	pub state: ProcessState,
	/// Its failures and pauses (ADR 0020). Interrupted, it creates no MUs and releases none.
	pub interruptions: Interruptions,
	/// Bumped when an interruption freezes its interval, so the exit queued for it is stale.
	stop_count: u32,
	/// What was left of its interval when an interruption froze it.
	frozen: Option<SimTime>,
	pub statistics: StatisticsKeeper,
	/// The kind of every MU it creates (ADR 0021): 0, the built-in MU, unless set.
	pub mu_kind: MuKindId,
	/// How many MUs it makes before it stops for good (ADR 0036), `u32::MAX` without a limit.
	pub limit: u32,
	/// Whether it works off an order list (ADR 0044, `crate::orders`). Its limit is then 0, so the
	/// check for that finds it, and a Source without one pays nothing for them.
	orders: bool,
	/// How many MUs it has made since Init.
	made: u32,
}
impl Source {
	pub fn new(
		object_id: u32,
		proc_time: SimTime,
		succ: Vec<u32>,
	) -> Source {
		Source {
			base: BaseObject { object_id, random_seed: 0 },
			content: None,
			proc_time,
			completion_time: None,
			ready_since: SimTime::ZERO,
			succ,
			succ_pointer: 0,
			distribution: Distributing::RoundRobin,
			state: ProcessState::Idle,
			interruptions: Interruptions::new(None),
			stop_count: 0,
			frozen: None,
			statistics: StatisticsKeeper::new(0),
			mu_kind: 0,
			limit: u32::MAX,
			orders: false,
			made: 0,
		}
	}
	/// Has it work off an order list, which the run has.
	pub(crate) fn work_off_orders(&mut self) {
		self.orders = true;
		self.limit = 0;
	}
	/// Makes its first MU at Init, unless its limit is 0 (ADR 0036) or no order begins then.
	fn first_mu(&mut self, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
		if self.made >= self.limit {
			return Ok(self.beyond_limit(context).ok());
		}
		self.create_mu(context).map(Some)
	}
	/// It has made all its limit allows: Idle for good (ADR 0036), unless it works off an order list
	/// (ADR 0044). Then it makes the next order's MU, or is Idle until one begins, which the event
	/// this gives is for if that time is known.
	#[cold]
	#[inline(never)]
	fn beyond_limit(&mut self, context: &mut EventContext) -> Result<EventTemplate, MaterialflowError> {
		if self.orders {
			let source = self.base.object_id;
			match context.next_order(source) {
				Next::Make(kind) => {
					let exit = self.make(kind, context);
					if let Some(mu) = &self.content {
						context.give_order_values(mu.id, source);
					}
					return Ok(exit);
				}
				Next::LookAfter(after) => {
					self.become_idle(context);
					return Ok(EventTemplate { eventtype: EventType::OrderDue, exec_time: after, object_id: source });
				}
				Next::Wait => {}
			}
		}
		self.become_idle(context);
		Err(MaterialflowError::NoMU)
	}
	fn become_idle(&mut self, context: &mut EventContext) {
		if self.state == ProcessState::Blocked {
			context.record(OccurrenceKind::Unblocked {
				object_id: self.base.object_id,
			});
		}
		self.state = ProcessState::Idle;
		self.completion_time = None;
	}
	/// Gives it failures, or none with `None`.
	pub fn set_failures(&mut self, failures: Option<FailureProfile>) {
		self.interruptions.set_failures(failures);
	}
	fn exit_event(&self, mu_id: u32, after: SimTime) -> EventTemplate {
		EventTemplate { eventtype: EventType::MUExit(ExitTicket { mu_id, stop_count: self.stop_count }), exec_time: after, object_id: self.base.object_id }
	}
	pub fn create_mu(&mut self, context: &mut EventContext) -> Result<EventTemplate, MaterialflowError> {
		if self.content.is_some() {
			return Err(MaterialflowError::NoMU);
		}
		// Made all its limit allows (ADR 0036), or working off an order list. One comparison without
		// either.
		if self.made >= self.limit {
			return self.beyond_limit(context);
		}
		Ok(self.make(self.mu_kind, context))
	}
	/// Makes an MU of this kind, giving the event of its exit. Inlined, so that a Source working off
	/// an order list has it to itself on its cold path.
	#[inline(always)]
	fn make(&mut self, kind: MuKindId, context: &mut EventContext) -> EventTemplate {
		let mu_id = context.new_mu_id();
		self.made += 1;
		let mut mu = MoveableUnit::new(mu_id, context.time, kind);
		// Its work plan comes with its kind (ADR 0026), and it starts at the plan's first step.
		mu.step = context.routing.first_step(kind);
		self.content = Some(mu);
		self.statistics.count_mu_in();
		log::info!("Source {} created MU {}", self.base.object_id, mu_id);
		// Its MU coming into being is its entry (ADR 0029).
		if let Some(mu) = &self.content {
			context.created(mu, self.base.object_id, self.proc_time);
			// Its class's attributes and the Source's values (ADR 0036): one check without extras.
			if context.decides_times() {
				context.made_with_extras(mu, self.base.object_id);
			}
		}
		if self.state == ProcessState::Blocked {
			context.record(OccurrenceKind::Unblocked { object_id: self.base.object_id });
		}
		self.state = ProcessState::Processing;
		self.completion_time = Some(context.time + self.proc_time);
		self.exit_event(mu_id, self.proc_time)
	}
	/// Whether its MU's interval is still running, or frozen, so it isn't ready to leave.
	fn in_interval(&self, now: SimTime) -> bool {
		self.frozen.is_some() || self.completion_time.is_some_and(|completion| completion > now)
	}
	/// Takes the MU out for user code (ADR 0029). Taken during its interval, the next MU comes when
	/// the interval ends, as if this one had left then. Taken once ready, the next interval starts
	/// now, as when an MU leaves.
	pub(crate) fn take_out(&mut self, mu_id: u32, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<MoveableUnit, crate::hooks::Refusal> {
		if self.content.as_ref().map(|mu| mu.id) != Some(mu_id) {
			return Err(crate::hooks::Refusal::new(format!("object {} doesn't hold MU {mu_id}", self.base.object_id)));
		}
		let mut mu = self.content.take().expect("checked above");
		mu.set_left_source(context.time);
		self.statistics.count_mu_out();
		if !self.in_interval(context.time) {
			for &successor in &self.succ {
				others.get_mut(successor).relist_blocked(self.base.object_id, None);
			}
			if let Ok(next) = self.create_mu(context) {
				context.schedule(next);
				if self.interruptions.is_interrupted() {
					self.stop_began(context);
				}
			}
		}
		self.update_statistics(context.time);
		Ok(mu)
	}
	fn handle_event(
		&mut self,
		context: &mut EventContext,
		eventtype: &EventType,
		others: &mut OtherObjects<'_>,
	) -> Result<(), RunTimeError> {
		match eventtype {
			// An exit queued before an interruption froze the interval is stale.
			&EventType::MUExit(ticket) if self.interruptions.is_interrupted() || ticket.stop_count != self.stop_count => Ok(()),
			&EventType::MUExit(_) => handle_source_mu_exit(self, context, others),
			// User code answered where its MU goes (ADR 0029). Answered as the MU was made, where the
			// distribution's moment has moved there, it waits for its interval.
			EventType::Decided if self.interruptions.is_interrupted() || self.content.is_none() || self.in_interval(context.time) => Ok(()),
			EventType::Decided => self.pass_on(context, others),
			&EventType::BlockedRetry { from } => {
				// Interrupted while its MU waits, it keeps its place in the line, as if refused
				// (spec issue 122).
				if self.interruptions.is_interrupted() && self.content.is_some() && self.state != ProcessState::Processing {
					others.get_mut(from).add_blocked(self.base.object_id, self.ready_since, true);
					return Ok(());
				}
				// successor notified that it became available; attempt to move
				if !self.is_exit_allowed() {
					return Ok(());
				}
				let moved = retry_move_to_successor(self, context, others, from).map_err(|_| RunTimeError {})?;
				// Once its MU has gone, its next MU's interval starts, scheduled before the
				// successor's event.
				if self.content.is_none() {
					if let Ok(next_ev) = self.create_mu(context) {
						context.schedule(next_ev);
					}
				}
				if let Some(entered) = moved {
					context.schedule(entered);
				}
				Ok(())
			}
			// Interrupted, it looks once that ends.
			EventType::OrderDue => {
				if context.looks_for_order(self.base.object_id) && !self.interruptions.is_interrupted() {
					self.look_for_order(context);
				}
				Ok(())
			}
			_ => self.handle_interruption(eventtype, context, others).unwrap_or(Err(RunTimeError {})),
		}
	}
	/// Tells the statistics what the Source ended up doing. It has no MU-level statistics. Inlined,
	/// as it was until the statistics kept loading and unloading (ADR 0034), which made the compiler
	/// call it from every event.
	#[inline(always)]
	fn update_statistics(&mut self, now: SimTime) {
		self.statistics.observe(now, MachineState::of(self.interruptions.most_serious(), &self.state), 0);
	}
	/// Waiting for an order, it makes the next one's first MU if it has begun.
	fn look_for_order(&mut self, context: &mut EventContext) {
		if let Ok(next) = self.beyond_limit(context) {
			context.schedule(next);
		}
	}
	fn become_blocked(&mut self, context: &mut EventContext) {
		if self.state != ProcessState::Blocked {
			context.record(OccurrenceKind::Blocked { object_id: self.base.object_id });
		}
		self.state = ProcessState::Blocked;
		self.completion_time = None;
	}
}

impl EventInterface for Source {
	fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> {
		let mut events: Vec<EventTemplate> = self
			.interruptions
			.first_failure(self.base.object_id)
			.into_iter()
			.collect();
		let outcome = match self.first_mu(context) {
			Ok(e) => {
				events.extend(e);
				Ok(events)
			}
			Err(_) => Err(InitError {}),
		};
		self.update_statistics(context.time);
		outcome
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
		self.content = None;
		self.completion_time = None;
		self.ready_since = SimTime::ZERO;
		self.succ_pointer = 0;
		self.state = ProcessState::Idle;
		self.interruptions.reset();
		self.stop_count = 0;
		self.frozen = None;
		self.statistics.reset();
		self.made = 0;
	}
	fn clear_statistics(&mut self, now: SimTime) {
		self.interruptions.clear_statistics(now, &self.statistics);
		self.statistics.clear(now);
	}
	fn report(&self, now: SimTime) -> ObjectState {
		ObjectState {
			id: self.base.object_id,
			kind: ObjectKind::Source,
			contents: self.content.iter().map(|mu| mu.id).collect(),
			content_kinds: self.content.iter().map(|mu| mu.kind()).collect(),
			process: self.state.clone(),
			interrupted: self.interruptions.most_serious(),
			interruptions: self.interruptions.list(),
			failure_profiles: self.interruptions.profile_states(now, &self.statistics),
			remaining: self.frozen.or(self.completion_time.map(|completion| completion.saturating_sub(now))),
			work: Vec::new(),
			blocked_predecessors: Vec::new(),
			successors: self.succ.clone(),
			capacity: Capacity::Limited(self.statistics.capacity()),
			process_time: None,
			configured_process_time: None,
			statistics: self.statistics.read(now),
			plan: None,
			fill: None,
			belt: None,
			positions: Vec::new(),
			cross: None,
			table: None,
			joining: None,
			made: (self.limit != u32::MAX && !self.orders).then_some(crate::report::SourceMade {
				made: u64::from(self.made),
				limit: u64::from(self.limit),
			}),
		}
	}
	fn glance(&self) -> crate::materialflow_objects::flows::Glance {
		crate::materialflow_objects::flows::Glance { held: usize::from(self.content.is_some()), process: self.state.clone(), interrupted: self.interruptions.most_serious() }
	}
	fn held_mu(&self, index: usize) -> Option<&crate::materialflow_objects::flows::MoveableUnit> {
		self.content.iter().nth(index)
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
impl MaterialFlow for Source {
	/// Only an MU whose interval has ended may leave. A retry can arrive during the interval,
	/// from a successor that listed the Source before its last MU went elsewhere.
	fn is_exit_allowed(&self) -> bool {
		self.state != ProcessState::Processing && !self.interruptions.is_interrupted()
	}
	fn is_entrance_allowed(&self) -> bool {
		false
	}
	fn process_mu_entrance(
		&mut self,
		_mu: MoveableUnit,
		_arrival: crate::routing::Arrival,
		_context: &mut EventContext,
	) -> Result<Option<EventTemplate>, MaterialflowError> {
		panic!("Source should not be processing MU entrance")
	}
	fn add_blocked(&mut self, _id_blocked: u32, _since: SimTime, _answering_retry: bool) {
		panic!("Source cannot receive blocked objects")
	}
	fn relist_blocked(&mut self, _id_blocked: u32, _next: Option<SimTime>) {}
	fn notify_blocked_predecessors(&mut self, _context: &mut EventContext) -> Result<(), MaterialflowError> {
		//source has no predecessors
		Ok(())
	}
}

impl SuccessorContainer for Source {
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
		self.state = ProcessState::Idle
	}
	/// An MU created at the start of an interval leaves at the end of it, and its lead time
	/// starts here. Time spent blocked in the Source is the Source's blocked time.
	fn take_content(&mut self, now: SimTime) -> Option<MoveableUnit> {
		let mut mu = self.content.take()?;
		mu.set_left_source(now);
		Some(mu)
	}
	fn offered_since(&self, _now: SimTime) -> Option<SimTime> {
		self.content.as_ref().map(|_| self.ready_since)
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
		(&self.statistics, crate::ObjectKind::Source)
	}
}

impl Interruptible for Source {
	fn interruption_parts(&mut self) -> (&mut Interruptions, &mut StatisticsKeeper, u32) {
		(&mut self.interruptions, &mut self.statistics, self.base.object_id)
	}
	/// Its interval freezes, so its next creation moves later by the interruption's length.
	fn stop_began(&mut self, context: &mut EventContext) {
		if self.state == ProcessState::Processing {
			self.frozen = self.completion_time.map(|completion| completion.saturating_sub(context.time));
			self.completion_time = None;
			self.stop_count += 1;
		}
	}
	/// Its interval carries on where it froze, or its waiting MU is offered again, keeping the
	/// ready time it had.
	fn stop_ended(&mut self, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
		if let Some(left) = self.frozen.take() {
			self.completion_time = Some(context.time + left);
			// Its MU may have been taken by user code meanwhile: the interval still ends then.
			let mu_id = self.content.as_ref().map_or(0, |mu| mu.id);
			context.schedule(self.exit_event(mu_id, left));
		} else if self.content.is_some() {
			self.pass_on(context, others)?;
		} else if self.orders && context.waits_for_order(self.base.object_id) {
			self.look_for_order(context);
		}
		Ok(())
	}
}
