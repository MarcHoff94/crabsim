
use crate::time::SimTime;
use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType};
use crate::report::ObjectState;
use crate::materialflow_objects::OtherObjects;
use crate::random_numbers::{Distribution, DistributionSampler};
use crate::statistics::StatisticsKeeper;
use crate::routing::Arrival;

/// An MU. Every object holding MUs pays for each, so it packs its departure time and kind into one
/// word (ADR 0027) and stays 16 bytes with its place in its work plan and its detour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveableUnit {
	pub id: u32,
	/// Its place in the run's table of work plan steps (ADR 0026): the step it is on its way to,
	/// or `NO_STEP` once its plan is done or it has none.
	pub(crate) step: u16,
	/// The destination it goes to before carrying on with its plan, set by a Station's detour and
	/// cleared when reached, or `NO_DESTINATION`.
	pub(crate) detour: DestinationId,
	/// When it left its Source in the low 48 bits, as milliseconds, and its kind in the high 16.
	packed: u64,
}

/// An MU kind's place in a model's table of them. A small number, so every MU pays little for it.
pub type MuKindId = u16;

/// A destination's place in a model's table of them (ADR 0025): an instance, or a class standing
/// for any of its instances.
pub type DestinationId = u16;

/// No destination: an MU without a detour, or none left in its plan.
pub const NO_DESTINATION: DestinationId = DestinationId::MAX;

/// No step: an MU with no work plan, or whose plan is done.
pub const NO_STEP: u16 = u16::MAX;

/// The bits of an MU's packed word that hold its departure time.
const DEPARTURE_BITS: u64 = (1 << 48) - 1;

/// The latest simulated time an MU can record as its departure, about 8,900 years (ADR 0027). A
/// run refuses to go beyond it.
pub const TIME_LIMIT: SimTime = SimTime::from_millis(DEPARTURE_BITS);

impl MoveableUnit {
	/// An MU of `kind` that left its Source at `left_source`, with no plan and no detour.
	#[inline]
	pub fn new(id: u32, left_source: SimTime, kind: MuKindId) -> MoveableUnit {
		debug_assert!(left_source <= TIME_LIMIT, "a run refuses to go beyond the time an MU can hold");
		MoveableUnit { id, step: NO_STEP, detour: NO_DESTINATION, packed: (left_source.as_millis() & DEPARTURE_BITS) | (u64::from(kind) << 48) }
	}

	/// A starting MU: the built-in kind, counting from Init, with no plan.
	pub fn starting(id: u32) -> MoveableUnit {
		MoveableUnit::new(id, SimTime::ZERO, 0)
	}

	/// When it left its Source, which is where its lead time starts. A starting MU counts from
	/// Init, and a Source sets this as the MU leaves.
	#[inline]
	pub fn left_source(&self) -> SimTime {
		SimTime::from_millis(self.packed & DEPARTURE_BITS)
	}

	#[inline]
	pub fn set_left_source(&mut self, at: SimTime) {
		debug_assert!(at <= TIME_LIMIT, "a run refuses to go beyond the time an MU can hold");
		self.packed = (self.packed & !DEPARTURE_BITS) | (at.as_millis() & DEPARTURE_BITS);
	}

	/// Its MU kind, its place in the model's table of them (ADR 0021): what its MU class and its
	/// Source make it, such as its footprint and work plan. 0, the built-in MU, for starting MUs.
	#[inline]
	pub fn kind(&self) -> MuKindId {
		(self.packed >> 48) as MuKindId
	}

	/// Whether it has somewhere left to go: a detour or a step of its plan. Checked on every
	/// entry, so models without work plans pay one comparison.
	#[inline]
	pub fn is_routed(&self) -> bool {
		self.step != NO_STEP || self.detour != NO_DESTINATION
	}
}

#[derive(Debug, Clone)]
pub struct BaseObject{
	pub object_id: u32,
	pub random_seed: u64,
}
/// The name of an object's only failure profile when none is given: what a model file's single
/// `failures` object is called.
pub const DEFAULT_FAILURE_NAME: &str = "Failures";

/// The kind of time that counts down to a failure profile's next failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeBasis {
	/// All time counts, whatever the object is doing.
	#[default]
	Simulation,
	/// All time but paused, idle and blocked included.
	Working,
	/// Only time busy, once however many MUs are in work. A Source is busy while it waits out its
	/// interval. Only Stations and Sources offer it.
	Processing,
}

#[derive(Clone)]
pub struct FailureProfile {
	/// Unique within its object.
	pub name: String,
	/// The profile's random-number stream within its object (ADR 0012): with the object's seed it
	/// gives the profile's failures, so adding or removing another profile changes nothing here.
	/// `None` is its place in the list, and stream 0 is the object's own seed, which is what a single
	/// profile from an older file had, so its failures don't change.
	pub stream: Option<u64>,
	/// What counts down to its next failure.
	pub time_basis: TimeBasis,
	/// The time counted on its basis at which its next failure is due. On simulation time this is
	/// never read: the failure simply comes when its event does.
	pub due: SimTime,
	pub active: bool,
	pub availablity: f32,
	pub mtbf: SimTime,
	pub dist_sampler_mttr: DistributionSampler,
	pub dist_sampler_mtbf: DistributionSampler,
	/// How the time between failures is drawn: a shape whose mean follows from the availability
	/// and the mean repair time, exponential by default, or a distribution given whole, from which
	/// the availability follows.
	pub between: TimeBetweenFailures,
	pub seed: u64,
	/// Since when this profile has been failing, if it is.
	pub failing_since: Option<SimTime>,
	/// How long it has failed since statistics began, not counting a failure in progress.
	pub time_failed: SimTime,
	/// How many failures began since statistics began.
	pub failures: u64,
}
/// How a failure profile draws the time from a repair to its next failure.
#[derive(Debug, Clone, PartialEq)]
pub enum TimeBetweenFailures {
	/// Exponential, its mean following from the availability and the mean repair time: the default.
	Exponential,
	/// Always the mean that follows from the availability and the mean repair time.
	Constant,
	/// Erlang with `k` phases, its mean following from the availability and the mean repair time.
	Erlang { k: usize },
	/// This distribution, whole: the availability follows from its mean.
	Given(Distribution),
}

impl FailureProfile {
	pub fn new(availablity: f32, distribution_mttr: Distribution, seed: u64) -> FailureProfile {
		let placeholder = distribution_mttr.with_mean(0.0);
		let mut result = FailureProfile {
			name: DEFAULT_FAILURE_NAME.to_string(),
			stream: None,
			time_basis: TimeBasis::Simulation,
			due: SimTime::ZERO,
			active: false,
			availablity,
			mtbf: SimTime::ZERO,
			dist_sampler_mttr: DistributionSampler::new(distribution_mttr, seed),
			dist_sampler_mtbf: DistributionSampler::new(placeholder, seed.wrapping_add(1)),
			between: TimeBetweenFailures::Exponential,
			seed,
			failing_since: None,
			time_failed: SimTime::ZERO,
			failures: 0,
		};
		result.set_availability(availablity);
		result
	}
	pub fn named(mut self, name: impl Into<String>) -> FailureProfile {
		self.name = name.into();
		self
	}
	pub fn with_stream(mut self, stream: u64) -> FailureProfile {
		self.stream = Some(stream);
		self
	}
	pub fn with_time_basis(mut self, time_basis: TimeBasis) -> FailureProfile {
		self.time_basis = time_basis;
		self
	}
	/// How the time between failures is drawn. Given whole, it sets the availability, whatever was
	/// given to `new`: its mean over its mean plus the mean repair time.
	pub fn with_time_between_failures(mut self, between: TimeBetweenFailures) -> FailureProfile {
		if let TimeBetweenFailures::Given(given) = &between {
			let up = given.mean();
			let repair = self.dist_sampler_mttr.params.mean();
			self.availablity = (up / (up + repair)) as f32;
			self.active = true;
		}
		self.between = between;
		if self.active {
			self.calculate_mtbf();
		}
		self
	}
	/// How long it has failed by `now`, a failure in progress included.
	pub fn failed_by(&self, now: SimTime) -> SimTime {
		self.time_failed + self.failing_since.map_or(SimTime::ZERO, |since| now.saturating_sub(since))
	}
	pub fn get_time_to_next_failure(&mut self) -> Result<Option<SimTime>,MaterialflowError> {
		if !self.active {
			return Ok(None);
		}
		Ok(Some(SimTime::from_millis_f64(self.dist_sampler_mtbf.sample())))
	}
	pub fn set_availability(&mut self, availablity: f32) {
		self.availablity = availablity;
		if availablity == 1.0 {
			self.active = false;
		} else {
			self.active = true;
			self.calculate_mtbf();
		};
	}

	pub fn reseed(&mut self, seed: u64) {
		self.seed = seed;
		self.dist_sampler_mttr = DistributionSampler::new(self.dist_sampler_mttr.params.clone(), seed);
		self.dist_sampler_mtbf = DistributionSampler::new(self.dist_sampler_mtbf.params.clone(), seed.wrapping_add(1));
	}

	fn calculate_mtbf(&mut self) {
		if self.availablity <= 0.0 || self.availablity >= 1.0 {
			panic!("FailureProfile: availablity must be in (0.0,1.0) range");
		}
		let mtbf_dist = match &self.between {
			TimeBetweenFailures::Given(given) => given.clone(),
			shape => {
				let mttr_mean = self.dist_sampler_mttr.params.mean();
				let mtbf_mean = mttr_mean / (1.0 / self.availablity as f64 - 1.0);
				match shape {
					TimeBetweenFailures::Constant => Distribution::CONSTANT { value: mtbf_mean },
					TimeBetweenFailures::Erlang { k } => Distribution::ERLANG { mean: mtbf_mean, k: *k },
					_ => Distribution::EXPONENTIAL { mean: mtbf_mean },
				}
			}
		};
		self.mtbf = SimTime::from_millis_f64(mtbf_dist.mean());
		self.dist_sampler_mtbf = DistributionSampler::new(mtbf_dist, self.seed.wrapping_add(1));
	}
}
/// An object's `report` in brief: the length of its `contents`, its `process` and the most serious
/// active interruption (`interrupted`), read without allocating. A test checks they agree.
#[derive(Debug, Clone, PartialEq)]
pub struct Glance {
	pub held: usize,
	pub process: ProcessState,
	pub interrupted: Option<crate::report::Interruption>,
}

// Errors and states
#[derive(Debug, Clone)]
#[derive(PartialEq)]
pub enum ProcessState {
	Processing,
	Blocked,
	Idle,
	/// A place is reserved for an MU a conveyor is handing over, whose booking point hasn't
	/// arrived yet (ADR 0023), and the object is doing nothing else.
	Receiving,
	/// A Station is taking the MU it holds in, for its load time, before working on it (ADR 0034).
	Loading,
	/// A Station is handing its finished MU over to the successor that took it, for its unload
	/// time (ADR 0034).
	Unloading,
	/// An Assembly station holds its main MU and waits for parts to load onto it (ADR 0036). It
	/// isn't busy, to the likely-bottleneck rule.
	WaitingForParts,
}
pub trait EventInterface {
	/// Prepares the object for a run and returns its first events. Called from the default state.
	fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError>;
	/// Handles an event, scheduling what follows through `context.schedule`, in the order the
	/// queue should take them: events at one time run in the order they were scheduled.
	fn execute_event(
		&mut self,
		context: &mut EventContext,
		eventtype: &EventType,
		others: &mut OtherObjects<'_>,
	) -> Result<(), RunTimeError>;
	/// Returns the object to its default state: every MU from the run is gone, and the
	/// configured settings and starting MUs are back.
	fn reset(&mut self);
	/// Reports the object's current state at simulation time `now`.
	fn report(&self, now: SimTime) -> ObjectState;
	/// How many MUs it holds and what it is doing, as `report` gives them, without building the
	/// report: what user code reads most (spec issue 156), at a few loads rather than allocations.
	fn glance(&self) -> Glance;
	/// The MU at `index` of `report`'s contents, without building them.
	fn held_mu(&self, index: usize) -> Option<&MoveableUnit>;
	/// Its statistics at `now`, as `report` gives them.
	fn statistics_now(&self, now: SimTime) -> crate::statistics::ObjectStatistics;
	/// Starts the object's statistics afresh from `now`, changing nothing else.
	fn clear_statistics(&mut self, now: SimTime);
	fn get_object_id(&self) -> &u32;
	fn set_object_id(&mut self, id: u32);
	fn set_random_seed(&mut self, seed: u64);
}

pub trait MaterialFlow: EventInterface {
	fn is_entrance_allowed(&self) -> bool;
	/// Whether it can take the MU offered at `now`. Only an object whose geometry counts asks
	/// about the MU (ADR 0021): the rest take any MU they have room for. Whoever offers an MU asks
	/// `accepts_with` instead: this one can't read what an Assembly station matches parts by, and
	/// refuses every part for one that does.
	fn accepts(&self, _offer: &Offer, _now: SimTime) -> bool {
		self.is_entrance_allowed()
	}
	/// The same, reading the MU's attributes and load where it must: an Assembly station matching
	/// its parts to its main MU (ADR 0036). Everything else answers as `accepts` does.
	fn accepts_with(&self, offer: &Offer, now: SimTime, _context: &EventContext) -> bool {
		self.accepts(offer, now)
	}
	/// Tells an object whose geometry counts who hands it the MU about to enter, and whether that MU
	/// lies crosswise, just before it enters. The rest ignore it.
	fn arriving(&mut self, _from: u32, _crosswise: bool) {}
	/// Reserves a place for the MU `mu_id` a conveyor is handing over, which it takes through
	/// `process_mu_entrance` once its booking point arrives (ADR 0023). Asked only after `accepts`
	/// said yes. A transfer once begun always finishes, even if the object is interrupted.
	fn reserve(&mut self, _mu_id: u32, _context: &mut EventContext) {}
	/// The event that wakes it, if it needs one, after a predecessor it refused has joined its
	/// line: a conveyor works out when there will be room for it.
	fn wake_on_listing(&mut self) -> Option<EventTemplate> {
		None
	}
	fn is_exit_allowed(&self) -> bool;
	/// Takes the MU, which has just arrived as `arrival` says: reaching its next destination has
	/// already moved it on (ADR 0026). Only a Station reads it, for its process time.
	fn process_mu_entrance(&mut self, mu: MoveableUnit, arrival: Arrival, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError>;
	/// Lists a predecessor it refused, whose MU has been ready to leave since `since`.
	/// `answering_retry` says the predecessor was answering this object's retry.
	fn add_blocked(&mut self, id_blocked: u32, since: SimTime, answering_retry: bool);
	/// A listed predecessor's MU has moved. It waits on by its next MU, ready since `next`, or
	/// gives up its place if it has none.
	fn relist_blocked(&mut self, id_blocked: u32, next: Option<SimTime>);
	/// Schedules a retry for each predecessor waiting for it, longest-waiting first.
	fn notify_blocked_predecessors(&mut self, context: &mut EventContext) -> Result<(), MaterialflowError>;
}

/// An MU a predecessor offers to an object whose geometry counts (ADR 0021), which needs to know
/// whether it fits and how it would come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
	pub kind: MuKindId,
	/// The MU's id, whose attributes an Assembly station matching its parts reads (ADR 0036).
	pub mu: u32,
	/// The predecessor offering it.
	pub from: u32,
	/// It comes from another geometry-aware object, with its front first rather than placed with
	/// its booking point at the start.
	pub from_belt: bool,
	/// It lies across the way it moves: it turned at a cross conveyor, keeping its orientation, so
	/// its width lies along its way.
	pub crosswise: bool,
}

/// What `obj` offers at `now`, if it has an MU to hand over.
pub fn offer_of<T: SuccessorContainer + EventInterface + ?Sized>(obj: &T, now: SimTime) -> Option<Offer> {
	obj.offered_mu(now).map(|mu| Offer { kind: mu.kind(), mu: mu.id, from: *obj.get_object_id(), from_belt: obj.on_belt(), crosswise: obj.offered_crosswise() })
}

/// A predecessor's place in the line for a successor to have room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
	/// When the MU it offered became ready to leave, which the line is ordered by.
	pub since: SimTime,
	pub id: u32,
	/// The successor has had room and sent it a retry. Until that retry is refused it isn't
	/// waiting: if its MU goes in or the retry finds it stopped, the place is gone.
	retried: bool,
}

/// Lists a predecessor as waiting with an MU ready to leave since `since`. The line is ordered by
/// that time, longest ready first, and those ready at the same instant in the order they were
/// listed (ADR 0018). One already listed keeps its place, and so does one whose retry from this
/// successor was just refused (`answering_retry`), so those still waiting keep their order.
#[inline]
pub fn list_blocked(blockedlist: &mut Vec<Waiting>, id_blocked: u32, since: SimTime, answering_retry: bool) {
	if let Some(at) = blockedlist.iter().position(|waiting| waiting.id == id_blocked) {
		let listed = &mut blockedlist[at];
		if !listed.retried {
			return;
		}
		if answering_retry {
			listed.retried = false;
			return;
		}
		// Its last retry came to nothing, so it lost that place and joins the line afresh.
		blockedlist.remove(at);
	}
	let waiting = Waiting { since, id: id_blocked, retried: false };
	match blockedlist.last() {
		// Nearly always the back: an MU refused now became ready now, or was listed before.
		Some(last) if last.since > since => {
			let at = blockedlist.iter().rposition(|listed| listed.since <= since).map_or(0, |last| last + 1);
			blockedlist.insert(at, waiting);
		}
		_ => blockedlist.push(waiting),
	}
}

/// A predecessor's MU has moved, so it gives up its place. If it has another MU ready to leave,
/// since `next`, it waits on by that one, wherever it was listed.
#[inline]
pub fn relist_blocked(blockedlist: &mut Vec<Waiting>, id_blocked: u32, next: Option<SimTime>) {
	let Some(at) = blockedlist.iter().position(|waiting| waiting.id == id_blocked) else {
		return;
	};
	blockedlist.remove(at);
	if let Some(since) = next {
		list_blocked(blockedlist, id_blocked, since, false);
	}
}

/// After code took out the MU an object held by its distribution hook's answer, has the object
/// pass on its next MU, if one may leave, as it does once code answers (ADR 0029): it waited in
/// no successor's line, so no retry would come. At this instant, after the move code is making,
/// so the next MU never overtakes the one code moved.
#[cold]
pub(crate) fn passes_on_after_hold(object_id: u32, next_may_leave: bool, context: &mut EventContext) {
	if next_may_leave {
		context.schedule(EventTemplate { eventtype: EventType::Decided, exec_time: SimTime::ZERO, object_id });
	}
}

/// Schedules one retry for each predecessor waiting, longest-waiting first. Each keeps its entry
/// until its retry is answered: refused, it is back in its place, and otherwise the place is
/// gone. Those whose last retry came to nothing aren't waiting, and go in the same pass.
pub fn retries_for_blocked(blockedlist: &mut Vec<Waiting>, from: u32, context: &mut EventContext) {
	blockedlist.retain_mut(|waiting| {
		if waiting.retried {
			return false;
		}
		waiting.retried = true;
		context.schedule(EventTemplate { eventtype: EventType::BlockedRetry { from }, exec_time: SimTime::ZERO, object_id: waiting.id });
		true
	});
}

/// Whether `from`, offering an MU, would get ahead of predecessors waiting in this line: it isn't
/// answering a retry, and some wait ahead of it, or at all if it isn't listed. An object whose room
/// comes between events, a conveyor, takes MUs only by retry while any wait, so that none reaches
/// the room ahead of them before its retries go out (ADR 0018).
#[inline]
pub fn waiting_ahead_of(blockedlist: &[Waiting], from: u32) -> bool {
	let own = blockedlist.iter().position(|waiting| waiting.id == from);
	if own.is_some_and(|at| blockedlist[at].retried) {
		return false;
	}
	blockedlist[..own.unwrap_or(blockedlist.len())].iter().any(|waiting| !waiting.retried)
}

/// The predecessors waiting in a line, longest-waiting first, for a state report.
pub fn waiting_ids(blockedlist: &[Waiting]) -> Vec<u32> {
	blockedlist.iter().filter(|waiting| !waiting.retried).map(|waiting| waiting.id).collect()
}

pub trait SuccessorContainer {
	fn successors(&self) -> &[u32];
	/// How the object picks a successor, kept with it so a weighted object remembers whose turn
	/// it is among successors that rank equal.
	fn distribution_mut(&mut self) -> &mut Distributing;
	fn succ_pointer(&self) -> usize;
	fn succ_pointer_mut(&mut self) -> &mut usize;
	fn clear_content_and_idle(&mut self);
	/// Hands over the next MU to leave, at time `now`. Which one that is, is the object's own
	/// business: its exit strategy.
	fn take_content(&mut self, now: SimTime) -> Option<MoveableUnit>;
	/// When the MU it would hand over at `now` became ready to leave, or `None` if it has none
	/// that may leave.
	fn offered_since(&self, now: SimTime) -> Option<SimTime>;
	/// The kind of the MU it would hand over at `now`, which a successor whose geometry counts
	/// needs to say whether it fits. `None` if it has none to hand over.
	fn offered_kind(&self, now: SimTime) -> Option<MuKindId>;
	/// The MU it would hand over at `now`, whose destination an object routing by destination
	/// reads (ADR 0025). `None` if it has none to hand over.
	fn offered_mu(&self, now: SimTime) -> Option<&MoveableUnit>;
	/// Whether it is a conveyor, whose MUs hand over to another conveyor with their front first.
	fn on_belt(&self) -> bool {
		false
	}
	/// Whether the MU it would hand over lies crosswise. Only a conveyor's can: an object without
	/// geometry passes its MUs on lengthwise.
	fn offered_crosswise(&self) -> bool {
		false
	}
	fn statistics_mut(&mut self) -> &mut StatisticsKeeper;
	/// Its statistics and kind, as a rule reads it (ADR 0030).
	fn statistics_and_kind(&self) -> (&StatisticsKeeper, crate::ObjectKind);
}

// Note: Do not re-export concrete sibling types here to avoid
// circular dependencies with `station.rs`/`source.rs` importing
// items from this module.

// try_to_move_to_successor helper (keeps generic movement logic near traits)
pub trait DistributionStrategy {
	/// Return the successor indices to try, in order, given the number of
	/// successors `n` and a starting pointer `start`. This runs on every move
	/// attempt, so it returns an iterator to avoid allocating.
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize>;
	/// Notes that the MU went to the successor at `idx`, so the next one starts after it.
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		*pointer = (idx + 1) % n;
	}
	/// Whether this offers the MU in answer to a successor's retry.
	fn answers_retry(&self) -> bool {
		false
	}
}

/// How an object picks the successor that receives its MU, at run time (ADR 0016).
#[derive(Debug, Clone, Default)]
pub enum Distributing {
	/// Each successor in turn, from the one after the last that received an MU.
	#[default]
	RoundRobin,
	/// By a ranking worked out when the run was built or a weight changed.
	Weighted(Ranked),
	/// Among the successors from which the MU's next destination can be reached (ADR 0025), by
	/// round robin or a ranking. Boxed, since only objects routing by destination pay for it.
	ByDestination(Box<ByDestination>),
	/// By user code's distribution hook (ADR 0029), which may hand the choice back to the object's
	/// own strategy. Boxed, since only objects with the hook pay for it.
	Code(Box<crate::hooks::Coded>),
	/// By when/then rules (ADR 0030), which may hand the choice back to the object's own
	/// strategy. Boxed, since only objects with rules pay for them.
	Rules(Box<crate::rules::Ruled>),
}

impl Distributing {
	/// Whether user code has been asked about this MU and hasn't answered yet: the object then
	/// leaves its state as it is, since the answer comes at the same instant.
	#[inline]
	pub fn awaits(&self, mu: Option<u32>) -> bool {
		match (self, mu) {
			(Distributing::Code(coded), Some(mu)) => coded.awaits(mu),
			_ => false,
		}
	}

	/// Whether user code answered hold for this MU. An object holding its MU waits in no
	/// successor's line, so when code takes that MU out, nothing would offer the next one on:
	/// the object has to try itself (`passes_on_after_hold`).
	pub fn holds(&self, mu: u32) -> bool {
		matches!(self, Distributing::Code(coded) if coded.decision(mu) == Some(crate::hooks::Decision::Hold))
	}

	/// Whether user code chooses: a distribution hook. Checked before anything else about code, so
	/// objects without it pay one comparison.
	#[inline]
	pub fn is_code(&self) -> bool {
		matches!(self, Distributing::Code(_))
	}

	/// The object's own strategy: itself, or the one a distribution hook hands back to.
	pub fn builtin_mut(&mut self) -> &mut Distributing {
		match self {
			Distributing::Code(coded) => &mut coded.builtin,
			Distributing::Rules(ruled) => &mut ruled.builtin,
			other => other,
		}
	}
}

/// An object routing by destination: which of its exits reach each destination, worked out when
/// the run is built, and what chooses among them.
#[derive(Debug, Clone)]
pub struct ByDestination {
	/// Round robin or weighted, never by destination again.
	pub then: Distributing,
	/// By destination, which of its exits reach it, or `None` where none does, and the MU is
	/// offered to every one.
	reaching: crate::distribution::Reaching,
}

impl ByDestination {
	/// Choosing by round robin until the run ranks the successors, from which exits reach each
	/// destination, by destination and then by exit.
	pub fn new(reaching: crate::distribution::Reaching) -> ByDestination {
		ByDestination { then: Distributing::RoundRobin, reaching }
	}
}

/// Offers an MU only to the exits that reach its next destination, in the order of the rule
/// that chooses among them, or to all when none does.
struct Toward<'a, S> {
	allowed: Option<&'a [bool]>,
	inner: S,
}

impl<S: DistributionStrategy> DistributionStrategy for Toward<'_, S> {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		let allowed = self.allowed;
		self.inner.order(n, start).filter(move |&idx| allowed.is_none_or(|allowed| allowed[idx]))
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		self.inner.moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		self.inner.answers_retry()
	}
}

/// The rule that chooses among the exits reaching an MU's destination.
enum Then<'a> {
	RoundRobin,
	Ranked(&'a mut Ranked),
}

/// One of two iterators, so `Then` needs no allocation.
enum Either<A, B> {
	A(A),
	B(B),
}

impl<A: Iterator<Item = usize>, B: Iterator<Item = usize>> Iterator for Either<A, B> {
	type Item = usize;
	fn next(&mut self) -> Option<usize> {
		match self {
			Either::A(a) => a.next(),
			Either::B(b) => b.next(),
		}
	}
}

impl DistributionStrategy for Then<'_> {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		match self {
			Then::RoundRobin => Either::A(RoundRobinStrategy.order(n, start)),
			Then::Ranked(ranked) => Either::B(ranked.order(n, start)),
		}
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		match self {
			Then::RoundRobin => RoundRobinStrategy.moved(idx, n, pointer),
			Then::Ranked(ranked) => ranked.moved(idx, n, pointer),
		}
	}
}

/// Where the MU `obj` would hand over at `now` goes next, or `NO_DESTINATION`.
fn offered_destination<T: SuccessorContainer + ?Sized>(obj: &T, context: &EventContext) -> DestinationId {
	obj.offered_mu(context.time).map_or(NO_DESTINATION, |mu| context.routing.next_destination(mu))
}

/// Runs `move_it` with the object's by-destination state taken out of it for the while, given the
/// exits that reach `destination` and the rule that chooses among them. Taking it out moves no
/// memory.
fn with_toward<T: SuccessorContainer, R>(obj: &mut T, destination: DestinationId, move_it: impl FnOnce(&mut T, Option<&[bool]>, Then<'_>) -> R) -> R {
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::ByDestination(by) = &mut distribution else {
		unreachable!("only an object routing by destination is moved toward one")
	};
	let ByDestination { then, reaching } = &mut **by;
	let allowed = reaching.get(usize::from(destination)).and_then(|exits| exits.as_deref());
	let then = match then {
		Distributing::RoundRobin => Then::RoundRobin,
		Distributing::Weighted(ranked) => Then::Ranked(ranked),
		Distributing::ByDestination(_) | Distributing::Code(_) | Distributing::Rules(_) => unreachable!("by destination chooses by round robin or weighted"),
	};
	let result = move_it(obj, allowed, then);
	*obj.distribution_mut() = distribution;
	result
}

/// A weighted object's successors, best first, those that rank equal taking turns.
#[derive(Debug, Clone)]
pub struct Ranked {
	/// Places among the exits, in groups that rank equal, the best group first.
	groups: Vec<Vec<usize>>,
	/// Within each group, the place in it to offer first.
	pointers: Vec<usize>,
	/// Each exit's group and place in it.
	place: Vec<(usize, usize)>,
}

impl Ranked {
	/// From groups of exit places, best first, that between them name every exit once.
	pub fn new(groups: Vec<Vec<usize>>) -> Ranked {
		let exits = groups.iter().map(Vec::len).sum();
		let mut place = vec![(0, 0); exits];
		for (group, members) in groups.iter().enumerate() {
			for (at, &exit) in members.iter().enumerate() {
				place[exit] = (group, at);
			}
		}
		let pointers = vec![0; groups.len()];
		Ranked { groups, pointers, place }
	}
}

impl DistributionStrategy for Ranked {
	fn order(&self, _n: usize, _start: usize) -> impl Iterator<Item = usize> {
		self.groups.iter().zip(&self.pointers).flat_map(|(group, &first)| (0..group.len()).map(move |i| group[(first + i) % group.len()]))
	}
	fn moved(&mut self, idx: usize, _n: usize, _pointer: &mut usize) {
		let (group, at) = self.place[idx];
		self.pointers[group] = (at + 1) % self.groups[group].len();
	}
}

pub struct RoundRobinStrategy;
impl DistributionStrategy for RoundRobinStrategy {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		(0..n).map(move |i| (start + i) % n)
	}
}

pub struct LowestIndexStrategy;
impl DistributionStrategy for LowestIndexStrategy {
	fn order(&self, n: usize, _start: usize) -> impl Iterator<Item = usize> {
		0..n
	}
}

/// New implementation that accepts a distribution strategy.
pub fn try_to_move_to_successor_with_strategy<
	T: SuccessorContainer + EventInterface + ?Sized,
	S: DistributionStrategy,
>(obj: &mut T, context: &mut EventContext, others: &mut OtherObjects<'_>, strategy: &mut S) -> Result<Option<EventTemplate>, MaterialflowError> {
	let n = obj.successors().len();
	if n == 0 {
		return Ok(None);
	}
	let pred_id = *obj.get_object_id();
	let mut chosen = None;
	for idx in strategy.order(n, obj.succ_pointer()) {
		let succ_id = obj.successors()[idx];
		// Only a successor whose geometry counts (ADR 0021) or that takes only some MUs (ADR 0036)
		// needs to know which MU, so the rest keep the cheaper question on this, the busiest path
		// of every run.
		let successor = others.get(succ_id);
		let geometry = successor.asks_which_mu();
		let allowed = if geometry {
			accepts_offered(obj, successor, context)
		} else {
			successor.is_entrance_allowed()
		};
		if allowed {
			// We selected a successor that appears able to accept an MU.
			// Now take the MU from the predecessor and attempt the transfer.
			if let Some(mu) = obj.take_content(context.time) {
				obj.statistics_mut().count_mu_out();
				let mu_id = mu.id;
				let seq = context.seq;
				// That MU is no longer waiting, so the object gives up its place wherever it was
				// refused, and waits on there by its next MU if it has one ready.
				let next = obj.offered_since(context.time);
				for &refused_by in obj.successors() {
					others.get_mut(refused_by).relist_blocked(pred_id, next);
				}
				context.moved(&mu, pred_id, succ_id);
				log::info!("seq={} MU {} moved from {} to {}", seq, mu_id, pred_id, succ_id);
				if geometry {
					arriving_from(others, succ_id, pred_id);
				}
				let entered = if context.decides_times() { enter_deciding_time_from(obj, others, succ_id, mu, context) } else { others.get_mut(succ_id).enter(mu, context) };
				match entered {
					Ok(entered) => {
						chosen = Some((idx, entered));
						break;
					}
					Err(_) => {
						// According to the requested semantics, process_mu_entrance
						// should not fail for a successor that reported allowed;
						// panic if it does to surface programming errors early.
						panic!(
							"process_mu_entrance unexpectedly failed for successor {} from predecessor {}",
							succ_id, pred_id
						);
					}
				}
			} else {
				return Ok(None);
			}
		} else {
			log::debug!(
				"seq={} Successor {} currently denies entrance; adding blocked predecessor {}",
				context.seq,
				succ_id,
				pred_id
			);
			if let Some(since) = obj.offered_since(context.time) {
				let successor = others.get_mut(succ_id);
				successor.add_blocked(pred_id, since, strategy.answers_retry());
				if !strategy.answers_retry() {
					if let Some(wake) = successor.wake_on_listing() {
						context.schedule(wake);
					}
				}
			}
		}
	}
	match chosen {
		Some((idx, entered)) => {
			// The next MU starts after the chosen successor.
			strategy.moved(idx, n, obj.succ_pointer_mut());
			Ok(entered)
		}
		None => Ok(None),
	}
}

/// Whether a successor whose geometry counts takes the MU `obj` offers. Kept out of the move loop,
/// which every run goes through for every move, so models without conveyors pay nothing for it.
#[cold]
#[inline(never)]
fn accepts_offered<T: SuccessorContainer + EventInterface + ?Sized>(obj: &T, successor: &crate::materialflow_objects::ModelObject, context: &EventContext) -> bool {
	offer_of(obj, context.time).is_some_and(|offer| successor.accepts_with(&offer, context.time, context))
}

/// Hands the MU `obj` passes on to a successor that may be a Station with time rules (ADR 0030),
/// `obj` read as the giver. Kept out of the move loop, so models without them pay one check.
#[cold]
#[inline(never)]
pub(crate) fn enter_deciding_time_from<T: SuccessorContainer + EventInterface + ?Sized>(
	obj: &T,
	others: &mut OtherObjects<'_>,
	successor: u32,
	mu: MoveableUnit,
	context: &mut EventContext,
) -> Result<Option<EventTemplate>, MaterialflowError> {
	let (keeper, kind) = obj.statistics_and_kind();
	let giver = crate::rules::Peer { id: *obj.get_object_id(), keeper, kind };
	// An object without geometry passes its MUs on lengthwise; a conveyor enters its own.
	crate::materialflow_objects::model_object::enter_deciding_time(others, successor, giver, mu, false, context)
}

/// Tells a successor whose geometry counts who hands it the MU entering now. Only the move loop's
/// objects without geometry come here, and they pass MUs on lengthwise.
#[cold]
#[inline(never)]
fn arriving_from(others: &mut OtherObjects<'_>, successor: u32, from: u32) {
	others.get_mut(successor).arriving(from, false);
}

/// Tries only one successor, whichever the other rules would have picked, and tells the object's
/// own rule where the MU went.
struct OnlySuccessor<'s, S>(usize, &'s mut S);
impl<S: DistributionStrategy> DistributionStrategy for OnlySuccessor<'_, S> {
	fn order(&self, _n: usize, _start: usize) -> impl Iterator<Item = usize> {
		std::iter::once(self.0)
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		self.1.moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		true
	}
}

/// Answers a retry by trying only the successor that sent it. Any other successor that has
/// room has sent retries of its own, to whoever has waited longest for it.
pub fn retry_move_to_successor<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	from: u32,
) -> Result<Option<EventTemplate>, MaterialflowError> {
	let Some(index) = obj.successors().iter().position(|&succ| succ == from) else {
		return Ok(None);
	};
	if context.records_decisions() {
		record_builtin(obj, context, others, Some(index));
	}
	match obj.distribution_mut() {
		Distributing::Code(_) => move_by_code(obj, context, others, Some(from)),
		Distributing::Rules(_) => move_by_rules(obj, context, others, Some(from)),
		Distributing::RoundRobin => try_to_move_to_successor_with_strategy(obj, context, others, &mut OnlySuccessor(index, &mut RoundRobinStrategy)),
		Distributing::Weighted(_) => with_ranked(obj, |obj, ranked| try_to_move_to_successor_with_strategy(obj, context, others, &mut OnlySuccessor(index, ranked))),
		Distributing::ByDestination(_) => with_toward(obj, offered_destination(obj, context), |obj, allowed, mut then| {
			try_to_move_to_successor_with_strategy(obj, context, others, &mut Toward { allowed, inner: OnlySuccessor(index, &mut then) })
		}),
	}
}

/// Runs `move_it` with the object's ranking taken out of it for the while, so both can be
/// borrowed at once. Taking it out moves no memory.
fn with_ranked<T: SuccessorContainer, R>(obj: &mut T, move_it: impl FnOnce(&mut T, &mut Ranked) -> R) -> R {
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Weighted(ranked) = &mut distribution else {
		unreachable!("only a weighted object is moved by its ranking")
	};
	let result = move_it(obj, ranked);
	*obj.distribution_mut() = distribution;
	result
}

/// Offers the MU it would hand over to its successors in the order of its distribution strategy,
/// as a conveyor does when its front MU reaches its end, and has the first that can take it
/// reserve a place for it, rather than moving it now (ADR 0023). Those that can't take it list it
/// as waiting. With `only`, it offers it to that successor alone, answering its retry. Returns the
/// successor that reserved a place.
pub fn try_to_reserve_successor<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	mu_id: u32,
	only: Option<u32>,
) -> Option<u32> {
	let index = match only {
		Some(from) => Some(obj.successors().iter().position(|&succ| succ == from)?),
		None => None,
	};
	if context.records_decisions() {
		record_builtin(obj, context, others, index);
	}
	match obj.distribution_mut() {
		Distributing::RoundRobin => match index {
			Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut OnlySuccessor(index, &mut RoundRobinStrategy)),
			None => reserve_with_strategy(obj, context, others, mu_id, &mut RoundRobinStrategy),
		},
		Distributing::Weighted(_) => with_ranked(obj, |obj, ranked| match index {
			Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut OnlySuccessor(index, ranked)),
			None => reserve_with_strategy(obj, context, others, mu_id, ranked),
		}),
		Distributing::ByDestination(_) => with_toward(obj, offered_destination(obj, context), |obj, allowed, mut then| match index {
			Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut Toward { allowed, inner: OnlySuccessor(index, &mut then) }),
			None => reserve_with_strategy(obj, context, others, mu_id, &mut Toward { allowed, inner: then }),
		}),
		Distributing::Code(_) => reserve_by_code(obj, context, others, mu_id, index),
		Distributing::Rules(_) => reserve_by_rules(obj, context, others, mu_id, index),
	}
}

/// Offers the MU a conveyor would hand over by its own strategy, `builtin`, for a distribution hook
/// that handed the choice back, with `index` the successor answering a retry. Its strategies are
/// wrapped in `ByCode`, so the reserving code on every conveyor's path keeps its one caller and
/// stays inlined there, as for `move_by_builtin`.
fn reserve_by_builtin<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	mu_id: u32,
	index: Option<usize>,
	builtin: &mut Distributing,
) -> Option<u32> {
	match builtin {
		Distributing::RoundRobin => match index {
			Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(OnlySuccessor(index, &mut RoundRobinStrategy))),
			None => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(RoundRobinStrategy)),
		},
		Distributing::Weighted(ranked) => match index {
			Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(OnlySuccessor(index, ranked))),
			None => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(ranked)),
		},
		Distributing::ByDestination(by) => {
			let destination = offered_destination(obj, context);
			let ByDestination { then, reaching } = &mut **by;
			let allowed = reaching.get(usize::from(destination)).and_then(|exits| exits.as_deref());
			let mut then = match then {
				Distributing::Weighted(ranked) => Then::Ranked(ranked),
				_ => Then::RoundRobin,
			};
			match index {
				Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(Toward { allowed, inner: OnlySuccessor(index, &mut then) })),
				None => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(Toward { allowed, inner: then })),
			}
		}
		Distributing::Code(_) | Distributing::Rules(_) => unreachable!("a distribution hook or rules hand back to the object's own strategy, never to code or rules"),
	}
}

/// Offers the MU a conveyor would hand over as user code's distribution hook answered (ADR 0029),
/// or asks it, once per MU, as `move_by_code` does for objects without geometry. A successor
/// answered is offered the MU alone, hold offers it nowhere, and default leaves it to the
/// conveyor's own strategy.
#[cold]
#[inline(never)]
fn reserve_by_code<T: SuccessorContainer + EventInterface>(obj: &mut T, context: &mut EventContext, others: &mut OtherObjects<'_>, mu_id: u32, index: Option<usize>) -> Option<u32> {
	let mu = obj.offered_mu(context.time).cloned()?;
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Code(coded) = &mut distribution else {
		unreachable!("only an object with a distribution hook is moved by code")
	};
	let answering = index.map(|index| obj.successors()[index]);
	let reserved = match coded.decision(mu.id) {
		Some(crate::hooks::Decision::Successor(to)) => match obj.successors().iter().position(|&succ| succ == to) {
			Some(exit) if answering.is_none_or(|from| from == to) => reserve_with_strategy(obj, context, others, mu_id, &mut ByCode(OneExit { exit, answering: answering.is_some() })),
			_ => None,
		},
		Some(crate::hooks::Decision::Hold) => None,
		// A time is refused as it is delivered, so none gets here.
		Some(crate::hooks::Decision::Default | crate::hooks::Decision::Time(_)) => reserve_by_builtin(obj, context, others, mu_id, index, &mut coded.builtin),
		None => {
			ask_once(coded, context, *obj.get_object_id(), mu.clone());
			None
		}
	};
	if reserved.is_some() {
		coded.forget_mu(mu.id);
	}
	*obj.distribution_mut() = distribution;
	reserved
}

/// Asks user code where the MU goes, unless it has been asked already, or a call asking it is
/// waiting, noted as the MU came in where the distribution's moment has moved there.
pub(crate) fn ask_once(coded: &mut crate::hooks::Coded, context: &mut EventContext, object: u32, mu: MoveableUnit) {
	if coded.asked != Some(mu.id) {
		coded.asked = Some(mu.id);
		if !context.is_asking(object, mu.id) {
			context.ask(object, mu, coded.function);
		}
	}
}

fn reserve_with_strategy<T: SuccessorContainer + EventInterface, S: DistributionStrategy>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	mu_id: u32,
	strategy: &mut S,
) -> Option<u32> {
	let n = obj.successors().len();
	let offer = offer_of(obj, context.time)?;
	let pred_id = *obj.get_object_id();
	let answering = strategy.answers_retry();
	let mut chosen = None;
	for idx in strategy.order(n, obj.succ_pointer()) {
		let succ_id = obj.successors()[idx];
		if others.get(succ_id).accepts_with(&offer, context.time, context) {
			chosen = Some((idx, succ_id));
			break;
		}
		if let Some(since) = obj.offered_since(context.time) {
			let successor = others.get_mut(succ_id);
			successor.add_blocked(pred_id, since, answering);
			if !answering {
				if let Some(wake) = successor.wake_on_listing() {
					context.schedule(wake);
				}
			}
		}
	}
	let (idx, succ_id) = chosen?;
	// Its front crosses the end now, as the successor reserves a place (ADR 0023). A Station
	// unloading hands its MU over whole at the end of its unload time.
	if context.has_hooks() && obj.on_belt() {
		front_crossed(obj, context, pred_id, succ_id);
	}
	others.get_mut(succ_id).reserve(mu_id, context);
	// Its MU no longer waits anywhere.
	for &refused_by in obj.successors() {
		others.get_mut(refused_by).relist_blocked(pred_id, None);
	}
	strategy.moved(idx, n, obj.succ_pointer_mut());
	Some(succ_id)
}

/// Notes the hooks at the front of the MU `obj` offers, as `succ_id` reserves a place for it.
#[cold]
#[inline(never)]
fn front_crossed<T: SuccessorContainer + EventInterface>(obj: &T, context: &mut EventContext, pred_id: u32, succ_id: u32) {
	if let Some(mu) = obj.offered_mu(context.time).cloned() {
		context.front_crossed(&mu, pred_id, succ_id);
	}
}

/// Offers only the exit at `exit`, not moving the object's turn on: a cross conveyor's MU, whose
/// exit was chosen already.
struct OneExit {
	exit: usize,
	answering: bool,
}

impl DistributionStrategy for OneExit {
	fn order(&self, _n: usize, _start: usize) -> impl Iterator<Item = usize> {
		std::iter::once(self.exit)
	}
	fn moved(&mut self, _idx: usize, _n: usize, _pointer: &mut usize) {}
	fn answers_retry(&self) -> bool {
		self.answering
	}
}

/// Offers the MU `obj` would hand over to the successor at `exit` alone, as `try_to_reserve_successor`
/// does, answering its retry if `answering`. Returns it if it reserved a place.
pub fn try_to_reserve_exit<T: SuccessorContainer + EventInterface>(obj: &mut T, context: &mut EventContext, others: &mut OtherObjects<'_>, mu_id: u32, exit: usize, answering: bool) -> Option<u32> {
	reserve_with_strategy(obj, context, others, mu_id, &mut OneExit { exit, answering })
}

/// Which of the exits in `allowed`, a bit per exit, `obj`'s own strategy picks for the MU, offered
/// at each exit as `offer` gives it: the first in its order whose successor would take it now,
/// otherwise the first in its order, which it then waits for. Its turn moves on past the one
/// picked. Only a cross conveyor chooses this way, as an MU is allowed in.
pub fn choose_exit<T: SuccessorContainer>(obj: &mut T, others: &OtherObjects<'_>, allowed: u8, offer: &dyn Fn(usize) -> Offer, context: &EventContext) -> Option<usize> {
	let mut distribution = std::mem::take(obj.distribution_mut());
	let mut pointer = obj.succ_pointer();
	let successors = obj.successors();
	// User code's answer of default leaves the choice to the cross conveyor's own strategy.
	let own = distribution.builtin_mut();
	let chosen = match own {
		Distributing::RoundRobin => pick_exit(&mut RoundRobinStrategy, successors, &mut pointer, others, allowed, offer, context),
		Distributing::Weighted(ranked) => pick_exit(ranked, successors, &mut pointer, others, allowed, offer, context),
		Distributing::ByDestination(by) => match &mut by.then {
			Distributing::Weighted(ranked) => pick_exit(ranked, successors, &mut pointer, others, allowed, offer, context),
			_ => pick_exit(&mut RoundRobinStrategy, successors, &mut pointer, others, allowed, offer, context),
		},
		Distributing::Code(_) | Distributing::Rules(_) => unreachable!("a distribution hook or rules hand back to the object's own strategy, never to code or rules"),
	};
	*obj.succ_pointer_mut() = pointer;
	*obj.distribution_mut() = distribution;
	chosen
}

fn pick_exit<S: DistributionStrategy>(strategy: &mut S, successors: &[u32], pointer: &mut usize, others: &OtherObjects<'_>, allowed: u8, offer: &dyn Fn(usize) -> Offer, context: &EventContext) -> Option<usize> {
	let n = successors.len();
	let usable = |idx: &usize| *idx < 8 && allowed & (1 << *idx) != 0;
	let exit = strategy.order(n, *pointer).filter(usable).find(|&idx| others.get(successors[idx]).accepts_with(&offer(idx), context.time, context)).or_else(|| strategy.order(n, *pointer).find(usable))?;
	strategy.moved(exit, n, pointer);
	Some(exit)
}

/// Combines the exits an object may use for its MU now, `allowed`, with those that reach its
/// destination, `toward`: those in both, or `allowed` alone if none is in both.
fn both(allowed: &[bool], toward: Option<&[bool]>) -> Vec<bool> {
	let both: Vec<bool> = allowed.iter().enumerate().map(|(idx, &ok)| ok && toward.is_none_or(|toward| toward.get(idx).copied().unwrap_or(false))).collect();
	if both.contains(&true) { both } else { allowed.to_vec() }
}

/// Offers an MU only to the exits in `allowed`, in the order of the strategy inside, or only to
/// the exit at `only`, answering its retry: a Disassembly station's carrier, which leaves by the
/// exits no unload entry names (ADR 0036). A type of its own, as `ByCode` is, so the move code is
/// compiled apart for it and the copies on every model's per-event path keep a single caller.
struct Among<'a, S> {
	allowed: &'a [bool],
	only: Option<usize>,
	inner: S,
}

impl<S: DistributionStrategy> DistributionStrategy for Among<'_, S> {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		let allowed = self.allowed;
		match self.only {
			Some(index) => Either::A(std::iter::once(index)),
			None => Either::B(self.inner.order(n, start).filter(move |&idx| allowed.get(idx).copied().unwrap_or(false))),
		}
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		self.inner.moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		self.only.is_some()
	}
}

/// The index of the exit to `from`, if it is one, and none without `from`; `Err` when `from` is
/// no successor of `obj`, or one that `allowed` leaves out.
fn exit_among<T: SuccessorContainer>(obj: &T, allowed: Option<&[bool]>, from: Option<u32>) -> Result<Option<usize>, ()> {
	let Some(from) = from else { return Ok(None) };
	match obj.successors().iter().position(|&succ| succ == from) {
		Some(index) if allowed.is_none_or(|allowed| allowed.get(index).copied().unwrap_or(false)) => Ok(Some(index)),
		_ => Err(()),
	}
}

/// Passes on the MU `obj` offers by its own strategy among the exits in `allowed` alone, or answers
/// the retry of `only`, if it is one of them: a Disassembly station's carrier (ADR 0036). Rules and
/// user code choose among every exit, as they say.
#[cold]
#[inline(never)]
pub(crate) fn move_among<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	allowed: &[bool],
	only: Option<u32>,
) -> Result<Option<EventTemplate>, MaterialflowError> {
	let chooses = matches!(obj.distribution_mut(), Distributing::Code(_) | Distributing::Rules(_));
	let Ok(index) = exit_among(obj, (!chooses).then_some(allowed), only) else { return Ok(None) };
	if context.records_decisions() {
		record_builtin(obj, context, others, index);
	}
	match obj.distribution_mut() {
		Distributing::Code(_) => move_by_code(obj, context, others, only),
		Distributing::Rules(_) => move_by_rules(obj, context, others, only),
		Distributing::RoundRobin => try_to_move_to_successor_with_strategy(obj, context, others, &mut Among { allowed, only: index, inner: RoundRobinStrategy }),
		Distributing::Weighted(_) => with_ranked(obj, |obj, ranked| try_to_move_to_successor_with_strategy(obj, context, others, &mut Among { allowed, only: index, inner: ranked })),
		Distributing::ByDestination(_) => with_toward(obj, offered_destination(obj, context), |obj, toward, then| {
			let allowed = both(allowed, toward);
			try_to_move_to_successor_with_strategy(obj, context, others, &mut Among { allowed: &allowed, only: index, inner: then })
		}),
	}
}

/// Has a successor among the exits in `allowed` reserve a place for MU `mu_id`, or only `only`, if
/// it is one of them, as `move_among` passes it on: a Disassembly station's carrier with an unload
/// time (ADR 0036).
#[cold]
#[inline(never)]
pub(crate) fn reserve_among<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
	mu_id: u32,
	allowed: &[bool],
	only: Option<u32>,
) -> Option<u32> {
	let chooses = matches!(obj.distribution_mut(), Distributing::Code(_) | Distributing::Rules(_));
	let index = exit_among(obj, (!chooses).then_some(allowed), only).ok()?;
	if context.records_decisions() {
		record_builtin(obj, context, others, index);
	}
	match obj.distribution_mut() {
		Distributing::Code(_) => reserve_by_code(obj, context, others, mu_id, index),
		Distributing::Rules(_) => reserve_by_rules(obj, context, others, mu_id, index),
		Distributing::RoundRobin => reserve_with_strategy(obj, context, others, mu_id, &mut Among { allowed, only: index, inner: RoundRobinStrategy }),
		Distributing::Weighted(_) => with_ranked(obj, |obj, ranked| reserve_with_strategy(obj, context, others, mu_id, &mut Among { allowed, only: index, inner: ranked })),
		Distributing::ByDestination(_) => with_toward(obj, offered_destination(obj, context), |obj, toward, then| {
			let allowed = both(allowed, toward);
			reserve_with_strategy(obj, context, others, mu_id, &mut Among { allowed: &allowed, only: index, inner: then })
		}),
	}
}

/// Backwards-compatible default that uses round-robin ordering.
pub fn try_to_move_to_successor<T: SuccessorContainer + EventInterface>(
	obj: &mut T,
	context: &mut EventContext,
	others: &mut OtherObjects<'_>,
) -> Result<Option<EventTemplate>, MaterialflowError> {
	// The one check every move pays for the built-in decision record (spec issue 253).
	if context.records_decisions() {
		record_builtin(obj, context, others, None);
	}
	match obj.distribution_mut() {
		Distributing::RoundRobin => try_to_move_to_successor_with_strategy(obj, context, others, &mut RoundRobinStrategy),
		Distributing::Weighted(_) => with_ranked(obj, |obj, ranked| try_to_move_to_successor_with_strategy(obj, context, others, ranked)),
		Distributing::ByDestination(_) => with_toward(obj, offered_destination(obj, context), |obj, allowed, then| {
			try_to_move_to_successor_with_strategy(obj, context, others, &mut Toward { allowed, inner: then })
		}),
		Distributing::Code(_) => move_by_code(obj, context, others, None),
		Distributing::Rules(_) => move_by_rules(obj, context, others, None),
	}
}

/// Passes on the MU `obj` offers by the object's own strategy, `builtin`, as `try_to_move_to_successor`
/// and `retry_move_to_successor` do, for a distribution hook that handed the choice back. It never
/// calls them, so they stay free of recursion and are inlined where every move goes through them.
fn move_by_builtin(obj: &mut dyn PassesOn, context: &mut EventContext, others: &mut OtherObjects<'_>, retry_from: Option<u32>, builtin: &mut Distributing) -> Result<Option<EventTemplate>, MaterialflowError> {
	let index = match retry_from {
		Some(from) => match obj.successors().iter().position(|&succ| succ == from) {
			Some(index) => Some(index),
			None => return Ok(None),
		},
		None => None,
	};
	match builtin {
		Distributing::RoundRobin => match index {
			Some(index) => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(OnlySuccessor(index, &mut RoundRobinStrategy))),
			None => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(RoundRobinStrategy)),
		},
		Distributing::Weighted(ranked) => match index {
			Some(index) => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(OnlySuccessor(index, ranked))),
			None => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(ranked)),
		},
		Distributing::ByDestination(by) => {
			let destination = offered_destination(obj, context);
			let ByDestination { then, reaching } = &mut **by;
			let allowed = reaching.get(usize::from(destination)).and_then(|exits| exits.as_deref());
			let mut then = match then {
				Distributing::Weighted(ranked) => Then::Ranked(ranked),
				_ => Then::RoundRobin,
			};
			match index {
				Some(index) => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(Toward { allowed, inner: OnlySuccessor(index, &mut then) })),
				None => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByCode(Toward { allowed, inner: then })),
			}
		}
		Distributing::Code(_) | Distributing::Rules(_) => unreachable!("a distribution hook or rules hand back to the object's own strategy, never to code or rules"),
	}
}

/// An object that passes MUs on, as one type: the code for a distribution hook is compiled once,
/// not once for each type of object, which kept the move code on every model's per-event path
/// from being compiled as it was (spec issue 156).
pub trait PassesOn: SuccessorContainer + EventInterface {}

impl<T: SuccessorContainer + EventInterface> PassesOn for T {}

/// A strategy used for a distribution hook that handed the choice back, doing exactly what the
/// strategy inside does. A type of its own, so the move code is compiled apart for it: the copies
/// on every model's per-event path keep a single caller each, and stay inlined there.
struct ByCode<S>(S);

impl<S: DistributionStrategy> DistributionStrategy for ByCode<S> {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		self.0.order(n, start)
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		self.0.moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		self.0.answers_retry()
	}
}

impl<S: DistributionStrategy> DistributionStrategy for &mut S {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		(**self).order(n, start)
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		(**self).moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		(**self).answers_retry()
	}
}

/// Passes on the MU `obj` offers as user code's distribution hook answered (ADR 0029), or asks it,
/// once per MU. With `retry_from`, it answers that successor's retry. An answer of a successor
/// offers the MU to it alone, waiting in its line only; hold offers it nowhere; and default hands
/// the choice to the object's own strategy, as without code.
#[cold]
#[inline(never)]
fn move_by_code(obj: &mut dyn PassesOn, context: &mut EventContext, others: &mut OtherObjects<'_>, retry_from: Option<u32>) -> Result<Option<EventTemplate>, MaterialflowError> {
	let Some(mu) = obj.offered_mu(context.time).cloned() else {
		return Ok(None);
	};
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Code(coded) = &mut distribution else {
		unreachable!("only an object with a distribution hook is moved by code")
	};
	let result = match coded.decision(mu.id) {
		Some(crate::hooks::Decision::Successor(to)) => match obj.successors().iter().position(|&succ| succ == to) {
			Some(exit) if retry_from.is_none_or(|from| from == to) => {
				try_to_move_to_successor_with_strategy(obj, context, others, &mut OneExit { exit, answering: retry_from.is_some() })
			}
			_ => Ok(None),
		},
		Some(crate::hooks::Decision::Hold) => Ok(None),
		// A time is refused as it is delivered, so none gets here.
		Some(crate::hooks::Decision::Default | crate::hooks::Decision::Time(_)) => move_by_builtin(obj, context, others, retry_from, &mut coded.builtin),
		None => {
			ask_once(coded, context, *obj.get_object_id(), mu.clone());
			Ok(None)
		}
	};
	// The MU it offered has moved on, so its answer goes with it.
	if obj.offered_mu(context.time).is_none_or(|offered| offered.id != mu.id) {
		coded.forget_mu(mu.id);
	}
	*obj.distribution_mut() = distribution;
	result
}

// ---------- Rules (ADR 0030) ----------

/// Offers the MU to the exits a rule listed, in its order, without moving the object's turn on.
struct Listed<'a>(&'a [usize]);

impl DistributionStrategy for Listed<'_> {
	fn order(&self, _n: usize, _start: usize) -> impl Iterator<Item = usize> {
		self.0.iter().copied()
	}
	fn moved(&mut self, _idx: usize, _n: usize, _pointer: &mut usize) {}
}

/// A line read a cell that has no value (ADR 0044): the run ends once this event is done, the MU
/// going on by the object's own strategy until then.
#[cold]
#[inline(never)]
fn unread(missing: crate::tables::Missing, context: &mut EventContext, mu: &MoveableUnit) -> crate::rules::Decided {
	context.fail_reading(missing, mu);
	crate::rules::Decided::Default
}

/// Passes on the MU `obj` offers as its rules decide (ADR 0030): to the exits a rule lists, in
/// order, the first free taking it; round robin or the object's ranking among some; or its own
/// strategy. With `retry_from`, it answers that successor's retry, if the rules would offer the
/// MU there now.
#[cold]
#[inline(never)]
fn move_by_rules(obj: &mut dyn PassesOn, context: &mut EventContext, others: &mut OtherObjects<'_>, retry_from: Option<u32>) -> Result<Option<EventTemplate>, MaterialflowError> {
	let Some(mu) = obj.offered_mu(context.time).cloned() else {
		return Ok(None);
	};
	let index = match retry_from {
		Some(from) => match obj.successors().iter().position(|&succ| succ == from) {
			Some(index) => Some(index),
			None => return Ok(None),
		},
		None => None,
	};
	let destination = context.routing.next_destination(&mu);
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Rules(ruled) = &mut distribution else {
		unreachable!("only an object with rules is moved by them")
	};
	let decided = if context.records_decisions() {
		ruled.decide_recorded(&mu, destination, false, obj.successors(), others, context, *obj.get_object_id())
	} else {
		ruled.decide(&mu, context.mu_facts(), destination, false, obj.successors(), others, context.time)
	};
	let decided = decided.unwrap_or_else(|missing| unread(missing, context, &mu));
	let result = match decided {
		crate::rules::Decided::Listed => match index {
			Some(index) if ruled.order.contains(&index) => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByRules(OnlySuccessor(index, &mut Listed(&ruled.order)))),
			Some(_) => Ok(None),
			None => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByRules(Listed(&ruled.order))),
		},
		crate::rules::Decided::RoundRobin(line) | crate::rules::Decided::Weighted(line) => {
			let ruled = &mut **ruled;
			let allowed = Some(ruled.masks[line].as_slice());
			let mut inner = match (&mut ruled.builtin, decided) {
				(Distributing::Weighted(ranked), crate::rules::Decided::Weighted(_)) => Then::Ranked(ranked),
				_ => Then::RoundRobin,
			};
			match index {
				Some(index) => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByRules(Toward { allowed, inner: OnlySuccessor(index, &mut inner) })),
				None => try_to_move_to_successor_with_strategy(obj, context, others, &mut ByRules(Toward { allowed, inner })),
			}
		}
		crate::rules::Decided::Default => move_by_builtin(obj, context, others, retry_from, &mut ruled.builtin),
	};
	*obj.distribution_mut() = distribution;
	result
}

/// As `move_by_rules`, for a conveyor whose front MU reaches its end: the successor that takes it
/// reserves a place (ADR 0023).
#[cold]
#[inline(never)]
fn reserve_by_rules<T: SuccessorContainer + EventInterface>(obj: &mut T, context: &mut EventContext, others: &mut OtherObjects<'_>, mu_id: u32, index: Option<usize>) -> Option<u32> {
	let mu = obj.offered_mu(context.time).cloned()?;
	let destination = context.routing.next_destination(&mu);
	let crosswise = obj.offered_crosswise();
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Rules(ruled) = &mut distribution else {
		unreachable!("only an object with rules is moved by them")
	};
	let decided = if context.records_decisions() {
		ruled.decide_recorded(&mu, destination, crosswise, obj.successors(), others, context, *obj.get_object_id())
	} else {
		ruled.decide(&mu, context.mu_facts(), destination, crosswise, obj.successors(), others, context.time)
	};
	let decided = decided.unwrap_or_else(|missing| unread(missing, context, &mu));
	let reserved = match decided {
		crate::rules::Decided::Listed => match index {
			Some(index) if ruled.order.contains(&index) => reserve_with_strategy(obj, context, others, mu_id, &mut ByRules(OnlySuccessor(index, &mut Listed(&ruled.order)))),
			Some(_) => None,
			None => reserve_with_strategy(obj, context, others, mu_id, &mut ByRules(Listed(&ruled.order))),
		},
		crate::rules::Decided::RoundRobin(line) | crate::rules::Decided::Weighted(line) => {
			let ruled = &mut **ruled;
			let allowed = Some(ruled.masks[line].as_slice());
			let mut inner = match (&mut ruled.builtin, decided) {
				(Distributing::Weighted(ranked), crate::rules::Decided::Weighted(_)) => Then::Ranked(ranked),
				_ => Then::RoundRobin,
			};
			match index {
				Some(index) => reserve_with_strategy(obj, context, others, mu_id, &mut ByRules(Toward { allowed, inner: OnlySuccessor(index, &mut inner) })),
				None => reserve_with_strategy(obj, context, others, mu_id, &mut ByRules(Toward { allowed, inner })),
			}
		}
		crate::rules::Decided::Default => reserve_by_builtin(obj, context, others, mu_id, index, &mut ruled.builtin),
	};
	*obj.distribution_mut() = distribution;
	reserved
}

/// What a cross conveyor's rules decide for the MU it lets in: an exit, or its own strategy.
pub enum RuleExit {
	Decided(Option<usize>),
	Builtin,
}

/// Which exit a cross conveyor's rules pick for the MU it lets in, offered at each exit as
/// `offer` gives it: of the exits a rule lists, the first whose successor would take it now,
/// otherwise the first; or among those a rule allows by round robin or the object's ranking; or
/// its own strategy, by its exits' destinations.
#[cold]
#[inline(never)]
pub fn choose_exit_by_rules<T: SuccessorContainer + EventInterface>(obj: &mut T, others: &OtherObjects<'_>, mu: &MoveableUnit, destination: DestinationId, crosswise: bool, offer: &dyn Fn(usize) -> Offer, context: &mut EventContext) -> RuleExit {
	let mut distribution = std::mem::take(obj.distribution_mut());
	let Distributing::Rules(ruled) = &mut distribution else {
		*obj.distribution_mut() = distribution;
		return RuleExit::Builtin;
	};
	let decided = if context.records_decisions() {
		ruled.decide_recorded(mu, destination, crosswise, obj.successors(), others, context, *obj.get_object_id())
	} else {
		ruled.decide(mu, context.mu_facts(), destination, crosswise, obj.successors(), others, context.time)
	};
	let decided = decided.unwrap_or_else(|missing| unread(missing, context, mu));
	let mut pointer = obj.succ_pointer();
	let successors = obj.successors();
	let exit = match decided {
		crate::rules::Decided::Listed => {
			let listed = &ruled.order;
			let exit = listed.iter().copied().find(|&exit| others.get(successors[exit]).accepts_with(&offer(exit), context.time, context)).or_else(|| listed.first().copied());
			RuleExit::Decided(exit)
		}
		crate::rules::Decided::RoundRobin(line) | crate::rules::Decided::Weighted(line) => {
			let ruled = &mut **ruled;
			let allowed = ruled.bits(line);
			RuleExit::Decided(match (&mut ruled.builtin, decided) {
				(Distributing::Weighted(ranked), crate::rules::Decided::Weighted(_)) => pick_exit(ranked, successors, &mut pointer, others, allowed, offer, context),
				_ => pick_exit(&mut RoundRobinStrategy, successors, &mut pointer, others, allowed, offer, context),
			})
		}
		crate::rules::Decided::Default => RuleExit::Builtin,
	};
	*obj.succ_pointer_mut() = pointer;
	*obj.distribution_mut() = distribution;
	exit
}

/// A strategy used for rules, doing exactly what the strategy inside does: a type of its own, so
/// the move code for rules is compiled apart and every model's own path keeps its callers.
struct ByRules<S>(S);

impl<S: DistributionStrategy> DistributionStrategy for ByRules<S> {
	fn order(&self, n: usize, start: usize) -> impl Iterator<Item = usize> {
		self.0.order(n, start)
	}
	fn moved(&mut self, idx: usize, n: usize, pointer: &mut usize) {
		self.0.moved(idx, n, pointer);
	}
	fn answers_retry(&self) -> bool {
		self.0.answers_retry()
	}
}


// ---------- The built-in decision record (spec issue 253) ----------

/// Records what the object's own strategy does with the MU it offers now, before it does it: the
/// successors in the order it offers it, each refusal with its reason, the one taking it being
/// found again by the move itself. Only while the run keeps the decision record, which the callers
/// check first, so every other run pays that one check; and only for the built-in strategies,
/// rules and code recording their own. With `only`, it answers that exit's retry.
#[cold]
#[inline(never)]
pub(crate) fn record_builtin(obj: &mut dyn PassesOn, context: &mut EventContext, others: &OtherObjects<'_>, only: Option<usize>) {
	let Some(mu) = obj.offered_mu(context.time).cloned() else { return };
	let n = obj.successors().len();
	if n == 0 {
		return;
	}
	let destination = context.routing.next_destination(&mu);
	let pointer = obj.succ_pointer();
	let distribution = std::mem::take(obj.distribution_mut());
	let ordered: Option<(crate::decisions::Builtin, Vec<usize>)> = match &distribution {
		Distributing::RoundRobin => Some((crate::decisions::Builtin::RoundRobin, RoundRobinStrategy.order(n, pointer).collect())),
		Distributing::Weighted(ranked) => Some((crate::decisions::Builtin::Weighted, ranked.order(n, pointer).collect())),
		Distributing::ByDestination(by) => {
			let allowed = by.reaching.get(usize::from(destination)).and_then(|exits| exits.as_deref());
			let (weighted, order): (bool, Vec<usize>) = match &by.then {
				Distributing::Weighted(ranked) => (true, ranked.order(n, pointer).collect()),
				_ => (false, RoundRobinStrategy.order(n, pointer).collect()),
			};
			let order = order.into_iter().filter(|&idx| allowed.is_none_or(|allowed| allowed[idx])).collect();
			Some((crate::decisions::Builtin::ByDestination { weighted }, order))
		}
		Distributing::Code(_) | Distributing::Rules(_) => None,
	};
	*obj.distribution_mut() = distribution;
	let Some((strategy, mut order)) = ordered else { return };
	if let Some(only) = only {
		order.retain(|&idx| idx == only);
		if matches!(strategy, crate::decisions::Builtin::RoundRobin | crate::decisions::Builtin::Weighted) {
			order = vec![only];
		}
	}
	let offer = offer_of(&*obj, context.time);
	let mut offered = Vec::new();
	let mut refused = Vec::new();
	for idx in order {
		let succ_id = obj.successors()[idx];
		let successor = others.get(succ_id);
		let takes = if successor.asks_which_mu() {
			offer
				.as_ref()
				.is_some_and(|offer| successor.accepts_with(offer, context.time, context))
		} else {
			successor.is_entrance_allowed()
		};
		offered.push(succ_id);
		if takes {
			break;
		}
		refused.push((succ_id, refusal(successor, context.time)));
	}
	let answer = crate::decisions::BuiltinAnswer { strategy, offered, refused, retry: only.is_some(), listed: None };
	context.record_decision(crate::decisions::RecordedDecision {
		object: *obj.get_object_id(),
		mu: mu.id,
		kind: mu.kind(),
		step: destination,
		by: crate::decisions::DecidedBy::Builtin,
		line: None,
		read: Vec::new(),
		answer: crate::decisions::Answer::Builtin(Box::new(answer)),
	});
}

/// Why `successor` refuses an MU now, read from its state.
pub(crate) fn refusal(successor: &crate::materialflow_objects::ModelObject, now: SimTime) -> crate::decisions::Refused {
	use crate::decisions::Refused;
	use crate::report::ObjectKind;
	let state = successor.report(now);
	if state.interrupted.is_some() {
		return Refused::Interrupted;
	}
	match state.kind {
		// Others waiting while its MUs still move, or none is on it: room comes, and they go first.
		ObjectKind::Conveyor | ObjectKind::CrossConveyor if !state.blocked_predecessors.is_empty() && state.positions.iter().all(|at| at.speed != 0.0) => Refused::OthersWaiting,
		ObjectKind::Conveyor | ObjectKind::CrossConveyor => Refused::Full,
		ObjectKind::Station | ObjectKind::Buffer if state.contents.len() as u64 >= state.capacity.limit() => Refused::Full,
		_ => Refused::Locked,
	}
}

/// Records a cross conveyor's choice of exit for the MU it lets in, before it makes it (spec issue
/// 253): the exits whose lists take the MU's next destination, `allowed`, a bit per exit, and the
/// order its own strategy offers them in with each refusal; or, with `allowed` 0, that it goes
/// straight across, to `straight`. Only while the run keeps the decision record.
#[cold]
#[inline(never)]
pub(crate) fn record_exit<T: SuccessorContainer + EventInterface>(obj: &mut T, context: &mut EventContext, others: &OtherObjects<'_>, mu: &MoveableUnit, allowed: u8, offer: &dyn Fn(usize) -> Offer, straight: Option<usize>) {
	use crate::decisions::{Builtin, BuiltinAnswer, Listed};
	let n = obj.successors().len();
	let pointer = obj.succ_pointer();
	let usable = |idx: &usize| *idx < 8 && allowed & (1 << *idx) != 0;
	let mut distribution = std::mem::take(obj.distribution_mut());
	let (strategy, order): (Builtin, Vec<usize>) = match distribution.builtin_mut() {
		Distributing::Weighted(ranked) => (Builtin::Weighted, ranked.order(n, pointer).filter(usable).collect()),
		Distributing::ByDestination(by) => match &by.then {
			Distributing::Weighted(ranked) => (Builtin::ByDestination { weighted: true }, ranked.order(n, pointer).filter(usable).collect()),
			_ => (Builtin::ByDestination { weighted: false }, RoundRobinStrategy.order(n, pointer).filter(usable).collect()),
		},
		_ => (Builtin::RoundRobin, RoundRobinStrategy.order(n, pointer).filter(usable).collect()),
	};
	*obj.distribution_mut() = distribution;
	let (listed, order) = if allowed == 0 { (Listed::StraightAcross, straight.into_iter().collect()) } else { (Listed::Exits(order.iter().map(|&idx| obj.successors()[idx]).collect()), order) };
	let mut offered = Vec::new();
	let mut refused = Vec::new();
	for idx in order {
		let succ_id = obj.successors()[idx];
		let successor = others.get(succ_id);
		offered.push(succ_id);
		if successor.accepts_with(&offer(idx), context.time, context) {
			break;
		}
		refused.push((succ_id, refusal(successor, context.time)));
	}
	let answer = BuiltinAnswer { strategy, offered, refused, retry: false, listed: Some(listed) };
	context.record_decision(crate::decisions::RecordedDecision {
		object: *obj.get_object_id(),
		mu: mu.id,
		kind: mu.kind(),
		step: context.routing.next_destination(mu),
		by: crate::decisions::DecidedBy::Builtin,
		line: None,
		read: Vec::new(),
		answer: crate::decisions::Answer::Builtin(Box::new(answer)),
	});
}

#[cfg(test)]
mod size_tests {
	use super::{MoveableUnit, TIME_LIMIT};
	use crate::time::SimTime;

	/// Every object holding MUs pays for each, so an MU's kind (ADR 0021), its step and its detour
	/// (ADR 0026) cost no room: 16 bytes, as before it had any (ADR 0027).
	#[test]
	fn an_mu_is_16_bytes() {
		assert_eq!(size_of::<MoveableUnit>(), 16);
	}

	#[test]
	fn an_mu_keeps_its_departure_time_and_kind_apart_up_to_the_limit() {
		let mut mu = MoveableUnit::new(7, TIME_LIMIT, u16::MAX);
		assert_eq!((mu.left_source(), mu.kind()), (TIME_LIMIT, u16::MAX));
		mu.set_left_source(SimTime::from_millis(1));
		assert_eq!((mu.left_source(), mu.kind()), (SimTime::from_millis(1), u16::MAX));
		let mu = MoveableUnit::new(8, TIME_LIMIT, 0);
		assert_eq!((mu.left_source(), mu.kind()), (TIME_LIMIT, 0));
		assert!(!mu.is_routed(), "a new MU has no plan and no detour");
	}

	#[test]
	fn the_limit_is_about_8900_years() {
		let years = TIME_LIMIT.as_secs_f64() / (365.25 * 86_400.0);
		assert!((8_900.0..8_930.0).contains(&years), "{years}");
	}
}
