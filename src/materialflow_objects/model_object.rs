//! How a run holds its objects: one `Vec` of this enum, indexed by object id, with successors
//! stored as ids. See ADR 0005.

use super::flows::{BaseObject, EventInterface, MaterialFlow, MoveableUnit};
#[cfg(test)]
use super::records_then_fails::RecordsThenFails;
use super::{Buffer, Conveyor, Drain, MultiStation, SingleStation, Source, TableObject};
use super::flows::{MuKindId, Offer, SuccessorContainer};
use crate::flows::FailureProfile;
use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType};
use crate::report::ObjectState;
use crate::routing::Arrival;
use crate::time::SimTime;

/// One material-flow object in a model.
#[derive(Clone)]
pub enum ModelObject {
    Source(Source),
    /// A Station of capacity 1.
    Station(SingleStation),
    /// A Station with a capacity above 1. Separate, so capacity 1 keeps its cheaper path.
    MultiStation(MultiStation),
    Buffer(Buffer),
    Drain(Drain),
    /// Boxed: it holds its MUs and the model's MU kinds, and every object in a run takes the size
    /// of the largest.
    Conveyor(Box<Conveyor>),
    /// A table (ADR 0044), which holds a place in the list and takes part in nothing. Boxed, so it
    /// is out of the way of the objects that do.
    Table(Box<TableObject>),
    /// No real object fails part way through an event, so only tests can exercise that.
    #[cfg(test)]
    RecordsThenFails(RecordsThenFails),
}

/// Runs the same code on whichever object this is.
macro_rules! on_the_object {
    ($self:expr, $object:ident => $body:expr) => {
        match $self {
            ModelObject::Source($object) => $body,
            ModelObject::Station($object) => $body,
            ModelObject::MultiStation($object) => $body,
            ModelObject::Buffer($object) => $body,
            ModelObject::Drain($object) => $body,
            ModelObject::Conveyor($object) => $body,
            ModelObject::Table($object) => $body,
            #[cfg(test)]
            ModelObject::RecordsThenFails($object) => $body,
        }
    };
}

impl ModelObject {
    pub fn as_station(&self) -> Option<&SingleStation> {
        match self {
            ModelObject::Station(station) => Some(station),
            _ => None,
        }
    }

    /// Whether it is a Station, of any capacity.
    pub fn is_station(&self) -> bool {
        matches!(self, ModelObject::Station(_) | ModelObject::MultiStation(_))
    }

    /// A Station's process time now, whatever its capacity.
    pub fn process_time(&self) -> Option<SimTime> {
        match self {
            ModelObject::Station(station) => Some(station.proc_time),
            ModelObject::MultiStation(station) => Some(station.proc_time),
            _ => None,
        }
    }

    /// A Station's process time now and in its default state, to change.
    pub(crate) fn process_times_mut(&mut self) -> Option<(&mut SimTime, &mut SimTime)> {
        match self {
            ModelObject::Station(station) => Some((&mut station.proc_time, &mut station.configured_proc_time)),
            ModelObject::MultiStation(station) => Some((&mut station.proc_time, &mut station.configured_proc_time)),
            _ => None,
        }
    }

    /// The object's failure profiles, in order. Empty if it has none.
    pub fn failure_profiles(&self) -> &[FailureProfile] {
        match self {
            ModelObject::Station(station) => station.interruptions.failure_profiles(),
            ModelObject::MultiStation(station) => station.interruptions.failure_profiles(),
            ModelObject::Source(source) => source.interruptions.failure_profiles(),
            ModelObject::Buffer(buffer) => buffer.interruptions.failure_profiles(),
            ModelObject::Drain(drain) => drain.interruptions.failure_profiles(),
            ModelObject::Conveyor(conveyor) => conveyor.interruptions.failure_profiles(),
            ModelObject::Table(_) => &[],
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => &[],
        }
    }

    /// Gives the object these failure profiles, replacing any it had.
    pub fn set_failure_profiles(&mut self, failures: Vec<FailureProfile>) {
        match self {
            ModelObject::Station(station) => station.interruptions.set_failure_profiles(failures),
            ModelObject::MultiStation(station) => station.interruptions.set_failure_profiles(failures),
            ModelObject::Source(source) => source.interruptions.set_failure_profiles(failures),
            ModelObject::Buffer(buffer) => buffer.interruptions.set_failure_profiles(failures),
            ModelObject::Drain(drain) => drain.interruptions.set_failure_profiles(failures),
            ModelObject::Conveyor(conveyor) => conveyor.interruptions.set_failure_profiles(failures),
            ModelObject::Table(_) => {}
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => {}
        }
    }

    pub fn as_drain(&self) -> Option<&Drain> {
        match self {
            ModelObject::Drain(drain) => Some(drain),
            _ => None,
        }
    }

    pub fn base(&self) -> &BaseObject {
        on_the_object!(self, object => &object.base)
    }

    /// Its successors' ids, in exit order. Empty for a Drain.
    pub fn successor_ids(&self) -> &[u32] {
        match self {
            ModelObject::Source(source) => &source.succ,
            ModelObject::Station(station) => &station.succ,
            ModelObject::MultiStation(station) => &station.succ,
            ModelObject::Buffer(buffer) => &buffer.succ,
            ModelObject::Conveyor(conveyor) => &conveyor.succ,
            ModelObject::Drain(_) | ModelObject::Table(_) => &[],
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => &[],
        }
    }

    /// Takes an MU moving in, after working out what reaching this object means for its work plan
    /// and detour (ADR 0026). Every MU enters an object through here. An MU with nowhere to go
    /// costs one comparison.
    #[inline]
    /// Its hook on entry, if it has one, was noted with the move (`EventContext::moved`).
    pub fn enter(&mut self, mut mu: MoveableUnit, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
        let arrival = if mu.is_routed() { context.routing.arrive(&mut mu, *self.get_object_id()) } else { Arrival::Unrouted };
        self.process_mu_entrance(mu, arrival, context)
    }

    /// The same as `enter`, a Station working on the MU for `decided`, its time rules' time, when
    /// it has one and the MU's plan step none of its own.
    pub(crate) fn enter_timed(&mut self, mut mu: MoveableUnit, decided: Option<SimTime>, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
        let arrival = if mu.is_routed() { context.routing.arrive(&mut mu, *self.get_object_id()) } else { Arrival::Unrouted };
        match self {
            ModelObject::Station(station) => station.take_in(mu, arrival, decided, context),
            ModelObject::MultiStation(station) => station.take_in(mu, arrival, decided, context),
            other => other.process_mu_entrance(mu, arrival, context),
        }
    }

    /// Takes the MU out of the object for user code, whatever it is doing (ADR 0029), or says why
    /// it can't.
    pub(crate) fn take_out(&mut self, mu_id: u32, context: &mut EventContext, others: &mut OtherObjects<'_>) -> Result<MoveableUnit, crate::hooks::Refusal> {
        match self {
            ModelObject::Source(source) => source.take_out(mu_id, context, others),
            ModelObject::Station(station) => station.take_out(mu_id, context, others),
            ModelObject::MultiStation(station) => station.take_out(mu_id, context, others),
            ModelObject::Buffer(buffer) => buffer.take_out(mu_id, context, others),
            ModelObject::Drain(_) => Err(crate::hooks::Refusal::new(format!("object {} is a Drain, which holds no MU", self.get_object_id()))),
            ModelObject::Conveyor(conveyor) => conveyor.take_out(mu_id, context, others),
            ModelObject::Table(_) => Err(crate::hooks::Refusal::new(format!("object {} is a table, which holds no MU", self.get_object_id()))),
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => Err(crate::hooks::Refusal::new("a test object holds no MU")),
        }
    }

    /// Gives the MU in work at a Station this much work from now, for user code (ADR 0029).
    pub(crate) fn set_work_time(&mut self, mu_id: u32, work: SimTime, context: &mut EventContext) -> Result<(), crate::hooks::Refusal> {
        match self {
            ModelObject::Station(station) => station.set_work_time(mu_id, work, context),
            ModelObject::MultiStation(station) => station.set_work_time(mu_id, work, context),
            _ => Err(crate::hooks::Refusal::new(format!("object {} isn't a Station, so it works on no MU", self.get_object_id()))),
        }
    }

    /// Whether it is a Station that code's process time for this MU, which has just entered, is
    /// still for (ADR 0044): not one that took it as a part, or no longer holds it.
    pub(crate) fn awaits_process_time(&self, mu_id: u32) -> bool {
        match self {
            ModelObject::Station(station) => station.awaits_process_time(mu_id),
            ModelObject::MultiStation(station) => station.awaits_process_time(mu_id),
            _ => false,
        }
    }

    /// Works on the MU for the time code gave (ADR 0044), at a Station that awaits it.
    pub(crate) fn give_process_time(&mut self, mu_id: u32, time: SimTime, context: &mut EventContext) {
        match self {
            ModelObject::Station(station) => station.give_process_time(mu_id, time, context),
            ModelObject::MultiStation(station) => {
                // It awaits the time, so it isn't refused.
                let _ = station.set_work_time(mu_id, time, context);
            }
            _ => {}
        }
    }

    /// Whether it asks which MU it is offered before taking one: an object whose geometry counts.
    #[inline]
    pub fn reads_mu_kind(&self) -> bool {
        matches!(self, ModelObject::Conveyor(_))
    }

    /// Whether it asks which MU it is offered before taking one: an object whose geometry counts,
    /// or an Assembly station, which takes only the MUs it names (ADR 0036). Asked at every move,
    /// so a Station checks one flag.
    #[inline]
    pub fn asks_which_mu(&self) -> bool {
        match self {
            ModelObject::Conveyor(_) => true,
            ModelObject::Station(station) => station.selects,
            _ => false,
        }
    }

    pub(crate) fn as_conveyor(&self) -> Option<&Conveyor> {
        match self {
            ModelObject::Conveyor(conveyor) => Some(conveyor),
            _ => None,
        }
    }

    pub(crate) fn as_conveyor_mut(&mut self) -> Option<&mut Conveyor> {
        match self {
            ModelObject::Conveyor(conveyor) => Some(conveyor),
            _ => None,
        }
    }

    /// The kind of MU it would pass on at `now`, if it has one to pass on.
    pub fn offered_kind(&self, now: SimTime) -> Option<MuKindId> {
        match self {
            ModelObject::Source(source) => source.offered_kind(now),
            ModelObject::Station(station) => station.offered_kind(now),
            ModelObject::MultiStation(station) => station.offered_kind(now),
            ModelObject::Buffer(buffer) => buffer.offered_kind(now),
            ModelObject::Conveyor(conveyor) => conveyor.offered_kind(now),
            _ => None,
        }
    }

    /// The MU it would pass on at `now` as an object whose geometry counts sees it, if it has one.
    pub fn offer(&self, now: SimTime) -> Option<Offer> {
        let crosswise = self.as_conveyor().is_some_and(|conveyor| conveyor.offered_crosswise());
        let mu = match self {
            ModelObject::Source(source) => source.offered_mu(now),
            ModelObject::Station(station) => station.offered_mu(now),
            ModelObject::MultiStation(station) => station.offered_mu(now),
            ModelObject::Buffer(buffer) => buffer.offered_mu(now),
            ModelObject::Conveyor(conveyor) => conveyor.offered_mu(now),
            _ => None,
        }?;
        Some(Offer { kind: mu.kind(), mu: mu.id, from: *self.get_object_id(), from_belt: self.reads_mu_kind(), crosswise })
    }

    /// Its kind, as views, figures and rules name it.
    pub fn kind(&self) -> crate::ObjectKind {
        use crate::ObjectKind;
        match self {
            ModelObject::Source(_) => ObjectKind::Source,
            ModelObject::Station(_) | ModelObject::MultiStation(_) => ObjectKind::Station,
            ModelObject::Buffer(_) => ObjectKind::Buffer,
            ModelObject::Drain(_) => ObjectKind::Drain,
            ModelObject::Conveyor(conveyor) if conveyor.cross().is_some() => ObjectKind::CrossConveyor,
            ModelObject::Conveyor(_) => ObjectKind::Conveyor,
            ModelObject::Table(_) => ObjectKind::Table,
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => ObjectKind::Station,
        }
    }

    /// Its statistics, which a rule reads (ADR 0030).
    pub fn statistics_keeper(&self) -> &crate::statistics::StatisticsKeeper {
        match self {
            ModelObject::Source(object) => &object.statistics,
            ModelObject::Station(object) => &object.statistics,
            ModelObject::MultiStation(object) => &object.statistics,
            ModelObject::Buffer(object) => &object.statistics,
            ModelObject::Drain(object) => &object.statistics,
            ModelObject::Conveyor(object) => &object.statistics,
            ModelObject::Table(object) => &object.statistics,
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => unreachable!("a test object has no rules"),
        }
    }

    /// Its statistics, to keep a stretch a rule reads.
    pub fn statistics_keeper_mut(&mut self) -> &mut crate::statistics::StatisticsKeeper {
        match self {
            ModelObject::Source(object) => &mut object.statistics,
            ModelObject::Station(object) => &mut object.statistics,
            ModelObject::MultiStation(object) => &mut object.statistics,
            ModelObject::Buffer(object) => &mut object.statistics,
            ModelObject::Drain(object) => &mut object.statistics,
            ModelObject::Conveyor(object) => &mut object.statistics,
            ModelObject::Table(object) => &mut object.statistics,
            #[cfg(test)]
            ModelObject::RecordsThenFails(_) => unreachable!("a test object has no rules"),
        }
    }

    /// How it picks a successor, if it has successors to pick from.
    pub fn distribution_mut(&mut self) -> Option<&mut crate::materialflow_objects::Distributing> {
        match self {
            ModelObject::Source(source) => Some(&mut source.distribution),
            ModelObject::Station(station) => Some(&mut station.distribution),
            ModelObject::MultiStation(station) => Some(&mut station.distribution),
            ModelObject::Buffer(buffer) => Some(&mut buffer.distribution),
            ModelObject::Conveyor(conveyor) => Some(&mut conveyor.distribution),
            _ => None,
        }
    }
}

impl EventInterface for ModelObject {
    fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> {
        on_the_object!(self, object => object.init(context))
    }
    fn execute_event(
        &mut self,
        context: &mut EventContext,
        eventtype: &EventType,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        on_the_object!(self, object => object.execute_event(context, eventtype, others))
    }
    fn reset(&mut self) {
        on_the_object!(self, object => object.reset())
    }
    fn report(&self, now: SimTime) -> ObjectState {
        on_the_object!(self, object => object.report(now))
    }
    fn glance(&self) -> crate::materialflow_objects::flows::Glance {
        on_the_object!(self, object => object.glance())
    }
    fn held_mu(&self, index: usize) -> Option<&crate::materialflow_objects::flows::MoveableUnit> {
        on_the_object!(self, object => object.held_mu(index))
    }
    fn statistics_now(&self, now: SimTime) -> crate::statistics::ObjectStatistics {
        on_the_object!(self, object => object.statistics_now(now))
    }
    fn clear_statistics(&mut self, now: SimTime) {
        on_the_object!(self, object => object.clear_statistics(now))
    }
    fn get_object_id(&self) -> &u32 {
        on_the_object!(self, object => object.get_object_id())
    }
    fn set_object_id(&mut self, id: u32) {
        on_the_object!(self, object => object.set_object_id(id))
    }
    fn set_random_seed(&mut self, seed: u64) {
        on_the_object!(self, object => object.set_random_seed(seed))
    }
}

impl MaterialFlow for ModelObject {
    fn is_entrance_allowed(&self) -> bool {
        on_the_object!(self, object => object.is_entrance_allowed())
    }
    fn is_exit_allowed(&self) -> bool {
        on_the_object!(self, object => object.is_exit_allowed())
    }
    fn accepts(&self, offer: &Offer, now: SimTime) -> bool {
        on_the_object!(self, object => object.accepts(offer, now))
    }
    fn accepts_with(&self, offer: &Offer, now: SimTime, context: &EventContext) -> bool {
        match self {
            ModelObject::Station(station) => station.accepts_with(offer, now, context),
            other => other.accepts(offer, now),
        }
    }
    fn arriving(&mut self, from: u32, crosswise: bool) {
        on_the_object!(self, object => object.arriving(from, crosswise))
    }
    fn reserve(&mut self, mu_id: u32, context: &mut EventContext) {
        on_the_object!(self, object => object.reserve(mu_id, context))
    }
    fn wake_on_listing(&mut self) -> Option<EventTemplate> {
        on_the_object!(self, object => object.wake_on_listing())
    }
    /// Inlined into every move, as it was while `enter` was its only caller.
    #[inline(always)]
    fn process_mu_entrance(&mut self, mu: MoveableUnit, arrival: Arrival, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
        on_the_object!(self, object => object.process_mu_entrance(mu, arrival, context))
    }
    fn add_blocked(&mut self, id_blocked: u32, since: SimTime, answering_retry: bool) {
        on_the_object!(self, object => object.add_blocked(id_blocked, since, answering_retry))
    }
    fn relist_blocked(&mut self, id_blocked: u32, next: Option<SimTime>) {
        on_the_object!(self, object => object.relist_blocked(id_blocked, next))
    }
    fn notify_blocked_predecessors(&mut self, context: &mut EventContext) -> Result<(), MaterialflowError> {
        on_the_object!(self, object => object.notify_blocked_predecessors(context))
    }
}

/// Hands the MU to `to` as `ModelObject::enter` does, a Station with time rules working on it for
/// the time they give (ADR 0030), worked out now, reading the other objects and `giver`, which hands
/// it over: whoever hands an MU over enters it through here, since a Station can't reach the others
/// as it takes it. Only a run whose Stations have time rules comes here
/// (`EventContext::decides_times`), so the rest keep `enter` as it was.
#[cold]
#[inline(never)]
pub(crate) fn enter_deciding_time(others: &mut OtherObjects<'_>, to: u32, giver: crate::rules::Peer<'_>, mu: MoveableUnit, crosswise: bool, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
    let own = others.get(to).process_time();
    let decided = decide_time(others, to, giver, own, &mu, crosswise, context);
    others.get_mut(to).enter_timed(mu, decided, context)
}

/// The time the lines of `to`, whose own process time is `own`, give the MU, if it has any.
#[inline]
fn decide_time(others: &OtherObjects<'_>, to: u32, giver: crate::rules::Peer<'_>, own: Option<SimTime>, mu: &MoveableUnit, crosswise: bool, context: &mut EventContext) -> Option<SimTime> {
    if context.records_decisions() {
        return decide_time_recorded(others, to, giver, own, mu, crosswise, context);
    }
    let decided = context.time_rules(to)?.decide(mu, context.mu_facts(), context.routing.next_destination(mu), crosswise, &crate::rules::Peers { others, giver }, context.time);
    // A cell without a value ends the run, once this event is done: until then the Station's own.
    decided.unwrap_or_else(|missing| {
        context.fail_reading(missing, mu);
        None
    })
}

/// Hands `to` an MU user code takes off its carrier, deciding its time as `enter_deciding_time`
/// does. No object hands it over, so every one but `to` is among the others: the giver is one the
/// lines can't name, `to` itself.
#[cold]
#[inline(never)]
pub(crate) fn enter_unloaded(objects: &mut [ModelObject], to: u32, mu: MoveableUnit, context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
    let (before, to_object) = objects.split_at_mut(to as usize);
    let (object, after) = to_object.split_at_mut(1);
    let others = OtherObjects::new(before, after);
    let giver = crate::rules::Peer { id: to, keeper: object[0].statistics_keeper(), kind: object[0].kind() };
    let own = object[0].process_time();
    let decided = decide_time(&others, to, giver, own, &mu, false, context);
    object[0].enter_timed(mu, decided, context)
}

/// Decides the MU's time at `to` as `enter_deciding_time` does, and records the decision with what
/// its lines read (the decision record, ADR 0030): the time a line gives, the Station's own, or its
/// work plan step's own time, which wins over the lines.
#[cold]
#[inline(never)]
fn decide_time_recorded(others: &OtherObjects<'_>, to: u32, giver: crate::rules::Peer<'_>, own: Option<SimTime>, mu: &MoveableUnit, crosswise: bool, context: &mut EventContext) -> Option<SimTime> {
    use crate::decisions::{Answer, DecidedBy, Noting, RecordedDecision};
    let step = context.routing.next_destination(mu);
    let mut noting = Noting::default();
    let decided = context.time_rules(to)?.decide_noting(mu, context.mu_facts(), step, crosswise, &crate::rules::Peers { others, giver }, context.time, &mut noting);
    let (line, decided) = match decided {
        Ok(decided) => decided,
        Err(missing) => {
            context.fail_reading(missing, mu);
            return None;
        }
    };
    let mut arriving = mu.clone();
    let answer = match (context.routing.arrive(&mut arriving, to), decided) {
        (Arrival::OnPlan(Some(time)), _) => Answer::PlanStep(time),
        (_, Some(time)) => Answer::Time(time),
        (_, None) => Answer::OwnTime(own.unwrap_or(SimTime::ZERO)),
    };
    let decision = RecordedDecision { object: to, mu: mu.id, kind: mu.kind(), step, by: DecidedBy::ProcessTime, line, read: noting.read, answer };
    context.record_decision(decision);
    decided
}

/// Every object in the model except the one handling the current event, by id. The run splits
/// its `Vec` around that object, so an object can reach its successors without shared ownership
/// or `unsafe`. Asking for the object itself panics, which is what a connection from an object
/// to itself does.
pub struct OtherObjects<'a> {
    before: &'a mut [ModelObject],
    after: &'a mut [ModelObject],
}

impl<'a> OtherObjects<'a> {
    pub(crate) fn new(before: &'a mut [ModelObject], after: &'a mut [ModelObject]) -> OtherObjects<'a> {
        OtherObjects { before, after }
    }

    pub fn get(&self, id: u32) -> &ModelObject {
        let id = id as usize;
        let own = self.before.len();
        if id < own {
            &self.before[id]
        } else {
            &self.after[id.wrapping_sub(own + 1)]
        }
    }

    pub fn get_mut(&mut self, id: u32) -> &mut ModelObject {
        let id = id as usize;
        let own = self.before.len();
        if id < own {
            &mut self.before[id]
        } else {
            &mut self.after[id.wrapping_sub(own + 1)]
        }
    }
}
