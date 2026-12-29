use crate::attributes::{AttributeId, SetTo};
use crate::error::{AdvanceFailure, RunError};
use crate::event::{EventContext, EventType, ScheduledEvent, NO_OBJECT};
use crate::flows::{EventInterface, MaterialFlow, Offer};
use crate::hooks::{CallKind, Decision, HookCall, HookError, HookFunction, HookTable, Hooks, Lifecycle, Refusal};
use crate::report::ObjectState;
use crate::distribution::DistributionRule;
use crate::materialflow_objects::{ByDestination, Conveyor, Distributing, ModelObject, OtherObjects, Ranked};
use crate::routing::Routing;
use std::sync::Arc;
use crate::report::{Occurrence, OccurrenceKind, Recording, RunState};
use crate::statistics::{ObjectStatistics, Periods};
use crate::search::{ColumnBy, ColumnFigure, SortBy, Term};
use crate::tables::{TableChange, TableError, TableErrorKind, TableId, Unwritten};
use crate::time::SimTime;
use std::collections::BinaryHeap;
use std::mem::size_of;

/// How many events a run processes at one simulation time before it reports a zero-time
/// loop. Far more than a legitimate model has happening at one instant, however large.
pub const ZERO_TIME_EVENT_LIMIT: u64 = 1_000_000;

/// What only runs judging expectations or with Stations' time rules carry (ADR 0030).
#[derive(Clone, Default)]
struct RunExtras {
    watches: Option<crate::watch::Watching>,
    times: Option<crate::rules::TimeTable>,
    /// The carriers' capacities, in a model that can carry (ADR 0036), carrying nothing: what
    /// every context starts from.
    loads: Option<crate::loads::Loads>,
    /// The MU attributes declared, in a model with any (ADR 0036): no MU having values yet.
    values: Option<crate::attributes::MuValues>,
    /// Objects' own attributes as Reset puts them back (ADR 0044), and the texts values are the
    /// places of.
    objects: Option<crate::attributes::ObjectValues>,
    texts: Option<crate::attributes::Texts>,
    /// The tables as Reset puts them back (ADR 0044).
    tables: Option<crate::tables::Tables>,
    /// The files code may use as Reset leaves them (ADR 0047), none read yet.
    files: Option<Box<crate::files::RunFiles>>,
    /// The MU classes counted (ADR 0036), counting nothing yet.
    classes: Option<crate::mu_classes::ClassCounts>,
}

/// What a bounded advance did.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundedAdvance {
    pub occurrences: Vec<Occurrence>,
    /// The clock reached the target. If not, events are still due by then.
    pub reached: bool,
}

/// One execution of a model, from its Init until it is reset or discarded.
///
/// A run only advances when asked, so how fast it goes is up to the caller. Every advance
/// returns the occurrences it was asked to record, which is none by default, and `state` gives
/// the fixed-size results at any time, including after an error. So a run with nothing else
/// attached is a headless run. It executes on one thread at a time, and can move between threads.
///
/// A clone is a checkpoint: it continues exactly as the original would have.
#[derive(Clone)]
pub struct SimulationRun {
    /// Indexed by object id.
    objects: Vec<ModelObject>,
    queue: BinaryHeap<ScheduledEvent>,
    time: SimTime,
    next_seq: u64,
    /// The simulation time `events_at_this_time` is counting.
    counted_time: SimTime,
    events_at_this_time: u64,
    seed: u64,
    /// Each object's stream, by id, which with the seed gives its random numbers.
    streams: Vec<u64>,
    /// Each object's distribution strategy, by id, from which the run ranks the successors of
    /// the weighted ones (ADR 0016).
    rules: Vec<DistributionRule>,
    /// The model's work plans and destinations (spec issue 148), which every event's context
    /// reads.
    routing: Arc<Routing>,
    initialised: bool,
    recording: Recording,
    statistics_since: SimTime,
    /// User code (ADR 0029), or `None` in a model without it. Taken out of the run while it runs.
    hooks: Option<Box<dyn Hooks>>,
    /// Which objects have which hooks, shared with every event's context.
    hook_table: Option<Arc<HookTable>>,
    /// A failure of the hooks around Reset, which can't fail, reported by the next Init.
    hook_error: Option<RunError>,
    /// The objects observers watch, with their values when last looked at (ADR 0038): `None` for
    /// a run without, which pays one check of it per event.
    observing: Option<Box<crate::observers::Observing>>,
    /// Whether Init has ended, so observers call: an MU class's too, which `observing` doesn't
    /// hold (nothing calls at Init, ADR 0038). Defensive for MU classes, and untested: no MU with
    /// declared attributes exists during Init today.
    observed: bool,
    /// The occurrences before it hold nothing recorded only for observers (ADR 0038).
    unkept_from: usize,
    /// The end of the measuring period in progress, or of the warm-up before it, or the end of time
    /// without either, so checking for one costs the per-event path a single comparison.
    period_end: SimTime,
    /// The objects whose rules read over a stretch (ADR 0030), whose buckets the run keeps.
    watched: Vec<u32>,
    /// When the next of their buckets begins: `SimTime::MAX` without any, so other models pay
    /// one comparison an event.
    stretch_next: SimTime,
    /// When statistics are cleared by themselves, zero for never, a setting Reset keeps.
    warm_up: SimTime,
    /// How long measuring periods are, a setting Reset keeps.
    measuring_period: Option<SimTime>,
    periods: Option<Periods>,
    /// Which MUs the watched objects take and every Station's time rules (ADR 0030), settings
    /// Reset keeps, which every event's context holds a copy of, behind one pointer: the run is
    /// read at every event, and a larger one cost the 6,006-object model.
    expectations: Option<Box<RunExtras>>,
    context: EventContext,
}

impl SimulationRun {
    /// A run of these objects, whose ids must match their positions. `ModelDescription` builds
    /// them that way.
    pub(crate) fn new(objects: Vec<ModelObject>, seed: u64, streams: Vec<u64>, rules: Vec<DistributionRule>, routing: Arc<Routing>) -> SimulationRun {
        debug_assert_eq!(objects.len(), streams.len(), "one stream per object");
        debug_assert_eq!(objects.len(), rules.len(), "one distribution strategy per object");
        let mut run = SimulationRun {
            streams,
            rules,
            objects,
            queue: BinaryHeap::new(),
            time: SimTime::ZERO,
            next_seq: 0,
            counted_time: SimTime::ZERO,
            events_at_this_time: 0,
            seed,
            initialised: false,
            recording: Recording::NOTHING,
            statistics_since: SimTime::ZERO,
            hooks: None,
            hook_table: None,
            hook_error: None,
            observing: None,
            observed: false,
            unkept_from: 0,
            period_end: SimTime::MAX,
            watched: Vec::new(),
            stretch_next: SimTime::MAX,
            warm_up: SimTime::ZERO,
            measuring_period: None,
            periods: None,
            expectations: None,
            context: EventContext::new(1, Recording::NOTHING).with_routing(routing.clone()),
            routing,
        };
        run.route_by_destination();
        run.rank_successors();
        run.context = run.default_context();
        run
    }

    /// Gives objects their rules (ADR 0030), each keeping its own strategy for `default`, and the
    /// objects the rules read over a stretch their buckets.
    pub(crate) fn attach_rules(&mut self, rules: &[(u32, Arc<crate::rules::Rules>)]) {
        for (id, rules) in rules {
            let Some(object) = self.objects.get_mut(*id as usize) else { continue };
            let successors: Vec<u32> = object.successor_ids().to_vec();
            if let Some(distribution) = object.distribution_mut() {
                let builtin = std::mem::take(distribution);
                let ruled = crate::rules::Ruled::new(Arc::clone(rules), builtin, &successors);
                if !ruled.stretches.is_empty() {
                    self.watched.push(*id);
                    self.stretch_next = SimTime::ZERO;
                }
                *distribution = Distributing::Rules(Box::new(ruled));
            }
        }
    }

    /// Gives Stations their process time by MU (ADR 0030), and the objects their lines read over a
    /// stretch their buckets. Whoever hands such a Station an MU decides its time first.
    pub(crate) fn attach_times(&mut self, times: &[(u32, Arc<crate::rules::TimeRules>)]) {
        let table = crate::rules::TimeTable::new(times);
        if table.has_stretches() {
            self.stretch_next = SimTime::ZERO;
        }
        self.expectations.get_or_insert_with(Box::default).times = Some(table);
        self.set_context(self.default_context());
    }

    /// Checks every MU entering these objects against these limits on which MUs each takes
    /// (ADR 0030), replacing any watches the run had, counting from nothing: in a run judging
    /// expectations, before Init. A setting, so Reset keeps it and starts counting afresh. A run
    /// that watches nothing pays nothing; one that does pays one check at each move into a
    /// watched object. What each saw is in `RunState::watches`, in this order.
    pub fn watch(&mut self, watches: Vec<crate::watch::Watch>) {
        self.expectations.get_or_insert_with(Box::default).watches =
            (!watches.is_empty()).then(|| crate::watch::Watching::new(watches));
        if self.expectations.as_ref().is_some_and(|extras| {
            extras.watches.is_none()
                && extras.times.is_none()
                && extras.loads.is_none()
                && extras.values.is_none()
                && extras.objects.is_none()
                && extras.texts.is_none()
                && extras.tables.is_none()
                && extras.files.is_none()
                && extras.classes.is_none()
        }) {
            self.expectations = None;
        }
        let mut context = std::mem::replace(&mut self.context, EventContext::new(1, Recording::NOTHING));
        context = context.with_watches(self.expectations.as_ref().and_then(|extras| extras.watches.as_ref()));
        self.context = context;
    }

    /// Whether Stations' time rules read over a stretch, whose buckets the run keeps in its
    /// context's copy.
    fn time_stretches(&self) -> bool {
        self.expectations.as_ref().and_then(|extras| extras.times.as_ref()).is_some_and(crate::rules::TimeTable::has_stretches)
    }

    /// Gives the run user code and which objects have which hooks (ADR 0029). An object with a
    /// distribution hook keeps its own strategy, which the hook can hand the choice back to.
    pub(crate) fn attach_hooks(&mut self, table: HookTable, hooks: Box<dyn Hooks>) {
        let mut table = table;
        table.set_belts(self.objects.iter().map(ModelObject::reads_mu_kind).collect());
        for (id, function) in table.distributions() {
            if let Some(distribution) = self.objects.get_mut(id as usize).and_then(ModelObject::distribution_mut) {
                let builtin = std::mem::take(distribution);
                *distribution = Distributing::Code(Box::new(crate::hooks::Coded::new(function, builtin)));
            }
        }
        self.observing = crate::observers::Observing::new(&table, &self.objects);
        self.hook_table = Some(Arc::new(table));
        self.set_context(self.default_context());
        self.hooks = Some(hooks);
    }

    /// The run's user code, if it has any, for reading what the code kept, such as its
    /// performance figures or its log lines.
    pub fn hooks(&self) -> Option<&dyn Hooks> {
        self.hooks.as_deref()
    }

    /// The same, to take what the code kept.
    pub fn hooks_mut(&mut self) -> Option<&mut (dyn Hooks + 'static)> {
        self.hooks.as_deref_mut()
    }

    /// A context for a run in its default state: new MU ids come after the highest starting MU's,
    /// and it knows where each starting MU is.
    fn default_context(&self) -> EventContext {
        let starting: Vec<(u32, u32)> = self.state().objects.iter().flat_map(|o| o.contents.iter().map(move |&mu| (mu, o.id))).collect();
        let highest_starting_mu = starting.iter().map(|&(mu, _)| mu).max().unwrap_or(0);
        let mut context = self.new_context(highest_starting_mu + 1);
        for (mu, object) in starting {
            context.starts_at(mu, object);
        }
        context
    }

    /// A context for events from now on, handing out MU ids from `first_mu_id`.
    fn new_context(&self, first_mu_id: u32) -> EventContext {
        EventContext::new(first_mu_id, self.context_recording())
            .with_routing(self.routing.clone())
            .with_hooks(self.hook_table.clone())
            .with_watches(
                self.expectations
                    .as_ref()
                    .and_then(|extras| extras.watches.as_ref()),
            )
            .with_times(
                self.expectations
                    .as_ref()
                    .and_then(|extras| extras.times.as_ref()),
            )
            .with_loads(
                self.expectations
                    .as_ref()
                    .and_then(|extras| extras.loads.as_ref()),
            )
            .with_values(self.expectations.as_ref().and_then(|extras| extras.values.as_ref()))
            .with_object_values(
                self.expectations.as_ref().and_then(|extras| extras.objects.as_ref()).map(crate::attributes::ObjectValues::fresh),
                self.expectations.as_ref().and_then(|extras| extras.texts.clone()),
            )
            .with_tables(self.expectations.as_ref().and_then(|extras| extras.tables.clone()))
            .with_files(self.expectations.as_ref().and_then(|extras| extras.files.clone()))
            .with_classes(self.expectations.as_ref().and_then(|extras| extras.classes.as_ref()))
    }

    /// A context for the run's start that keeps objects' own attributes and tables as they were set
    /// before it (ADR 0044), as a process time set before Init is kept, and the files code used in the
    /// hook after Reset.
    fn starting_context(&self) -> EventContext {
        self.default_context().with_object_values(self.context.object_values().cloned(), self.context.texts().cloned()).with_tables(self.context.tables().cloned()).with_files(self.context.files().cloned().map(Box::new))
    }

    /// Counts the MUs of these MU classes in the run (ADR 0036), each class given as its kinds and
    /// those of the classes derived from it: how many now, on average and at most since statistics
    /// began, and for carriers the share carrying nothing. A setting, so Reset keeps it; give it
    /// before Init. Only a run asked to count pays: a few counts where MUs come and go and where a
    /// carrier's load empties or fills. The figures are in `RunState::mu_classes`, in this order.
    pub fn count_mu_classes(&mut self, groups: Vec<Vec<crate::flows::MuKindId>>) {
        self.expectations.get_or_insert_with(Box::default).classes =
            (!groups.is_empty()).then(|| crate::mu_classes::ClassCounts::new(&groups));
        self.set_context(self.starting_context());
    }

    /// Lets the run's MUs carry others (ADR 0036): a carrier of each MU kind carries up to its
    /// capacity, by `MuKindId`. Only a model that can carry has a table of loads.
    pub(crate) fn attach_loads(&mut self, capacities: Vec<u32>) {
        self.expectations.get_or_insert_with(Box::default).loads =
            Some(crate::loads::Loads::new(Arc::new(capacities)));
        self.set_context(self.default_context());
    }

    /// Gives the run's MUs attributes (ADR 0036): each made with its class's defaults and its
    /// Source's values. Only a model declaring some has a table of values.
    pub(crate) fn attach_values(&mut self, declared: crate::attributes::Declared) {
        self.expectations.get_or_insert_with(Box::default).values = Some(crate::attributes::MuValues::new(Arc::new(declared)));
        self.set_context(self.default_context());
    }

    /// Gives objects attributes of their own (ADR 0044), and the run the texts of its attributes.
    pub(crate) fn attach_object_values(&mut self, declared: &std::collections::HashMap<u32, Vec<(crate::attributes::AttributeId, f64)>>, texts: &[String]) {
        let values = (!declared.is_empty()).then(|| crate::attributes::ObjectValues::new(self.objects.len(), declared));
        let texts = (!texts.is_empty()).then(|| crate::attributes::Texts::new(texts));
        let extras = self.expectations.get_or_insert_with(Box::default);
        extras.objects = values;
        extras.texts = texts;
        self.set_context(self.default_context());
    }

    /// Gives the run its model's tables (ADR 0044), sharing their rows with the model until code
    /// changes them, and the texts their cells may be the places of.
    pub(crate) fn attach_tables(&mut self, tables: crate::tables::ModelTables, texts: &[String]) {
        let tables = crate::tables::Tables::new(tables, self.objects.len() as u32);
        let extras = self.expectations.get_or_insert_with(Box::default);
        extras.tables = Some(tables);
        extras.texts.get_or_insert_with(|| crate::attributes::Texts::new(texts));
        self.set_context(self.default_context());
    }

    /// Gives the run the CSV files its code may use (ADR 0047), and the form they have.
    pub(crate) fn attach_files(&mut self, files: crate::files::RunFiles) {
        self.expectations.get_or_insert_with(Box::default).files = Some(Box::new(files));
        self.set_context(self.default_context());
    }

    /// Every write of a file that code made and nobody took yet, oldest first, to be written now by
    /// whoever advances the run: only the newest of each file, unless every one is asked for
    /// (`give_every_write`). Nothing else writes them, and they are kept until taken.
    pub fn take_written_files(&mut self) -> Vec<crate::files::WrittenFile> {
        self.context.files_mut().map(crate::files::RunFiles::take_written).unwrap_or_default()
    }

    /// Whether `take_written_files` gives every write, as for writing each at its own time, rather
    /// than the newest of each file. Off by default, so a run nobody takes them from stays small.
    /// Reset keeps it.
    pub fn give_every_write(&mut self, on: bool) {
        if let Some(files) = self.context.files_mut() {
            files.give_every_write(on);
        }
        if let Some(files) = self.expectations.as_mut().and_then(|extras| extras.files.as_mut()) {
            files.give_every_write(on);
        }
    }

    /// How many writes code has made since the run was built, but for those of tables that never
    /// write: the number of the next one.
    pub(crate) fn writes_made(&self) -> u64 {
        self.context.files().map_or(0, crate::files::RunFiles::made)
    }

    /// The files this run's code read, by name, each as it was then: what its result rests on beside
    /// the model and the seed.
    pub fn files_read(&self) -> &[Arc<crate::files::FileContent>] {
        self.context.files().map_or(&[], crate::files::RunFiles::read)
    }

    /// Whether code may write a file in the hook before Reset, whose rows are then those at the time
    /// the run stands at.
    pub(crate) fn may_write_at_reset(&self) -> bool {
        self.context.files().is_some() && self.hook_table.as_ref().is_some_and(|table| table.lifecycle(Lifecycle::BeforeReset).is_some())
    }

    /// Gives every object routing by destination its table of which exits reach each
    /// destination (ADR 0025). Done once, when the run is built: connections don't change.
    fn route_by_destination(&mut self) {
        let tables = crate::distribution::reaching(&self.objects, &self.rules, &self.routing);
        for (object, table) in self.objects.iter_mut().zip(tables) {
            if let (Some(table), Some(distribution)) = (table, object.distribution_mut()) {
                *distribution = Distributing::ByDestination(Box::new(ByDestination::new(table)));
            }
        }
    }

    /// Ranks the successors of every weighted object again from the objects' values now, with
    /// their turns among equals starting afresh. Done when the run is built, at Reset and when a
    /// value changes, never per event. Costs nothing in a model of round robin only.
    fn rank_successors(&mut self) {
        if self.rules.iter().all(|rule| rule.weighted().is_none()) {
            return;
        }
        let rankings = crate::distribution::rankings(&self.objects, &self.rules);
        for (object, ranking) in self.objects.iter_mut().zip(rankings) {
            if let (Some(ranking), Some(distribution)) = (ranking, object.distribution_mut().map(Distributing::builtin_mut)) {
                let ranked = Distributing::Weighted(Ranked::new(ranking.groups));
                match distribution {
                    Distributing::ByDestination(by) => by.then = ranked,
                    _ => *distribution = ranked,
                }
            }
        }
    }

    /// Sets which kinds of occurrence this run keeps, from now on. It is a setting rather than
    /// part of a run's progress, so Reset leaves it alone.
    pub fn set_recording(&mut self, recording: Recording) {
        self.recording = recording;
        self.context.set_recording(self.context_recording());
    }

    /// Puts a new context in place, which holds no occurrences yet.
    fn set_context(&mut self, context: EventContext) {
        self.context = context;
        self.unkept_from = 0;
    }

    /// Drops the occurrences recorded only for observers since it last did (ADR 0038).
    fn drop_unkept(&mut self) {
        let recording = self.context_recording();
        if !self.recording.covers(recording) {
            self.context.drop_since(self.unkept_from, self.recording);
        }
        self.unkept_from = self.context.occurrence_count();
    }

    /// Hands over what was recorded, without what was recorded only for observers.
    fn take_occurrences(&mut self) -> Vec<Occurrence> {
        if self.observing.is_some() || cfg!(feature = "check-reports") {
            self.drop_unkept();
        }
        self.unkept_from = 0;
        self.context.take_occurrences()
    }

    /// What the run records: what it was asked to, and with observed objects the occurrences
    /// that say where values may have changed (ADR 0038).
    fn context_recording(&self) -> Recording {
        if self.observing.is_some() || cfg!(feature = "check-reports") { self.recording.and(Recording::CHANGES) } else { self.recording }
    }

    /// Starts every object's statistics afresh from the current time, such as at the end of a
    /// warm-up. It changes nothing else, so random numbers and event order stay the same.
    /// Forgets what every rule's stretches kept, so they start afresh with the statistics.
    fn clear_stretches(&mut self) {
        for &id in &self.watched {
            if let Some(Distributing::Rules(ruled)) = self.objects[id as usize].distribution_mut() {
                ruled.clear_stretches();
            }
        }
        if let Some(times) = self.context.times_mut() {
            times.clear_stretches();
        }
        self.stretch_next = if self.watched.is_empty() && !self.time_stretches() { SimTime::MAX } else { SimTime::ZERO };
    }

    /// Keeps the buckets of every stretch a rule reads up to `now`, before the event at `now`
    /// changes anything (ADR 0030).
    #[cold]
    #[inline(never)]
    fn roll_stretches(&mut self, now: SimTime) {
        let mut next = SimTime::MAX;
        for &id in &self.watched {
            let Some(distribution) = self.objects[id as usize].distribution_mut() else { continue };
            let mut taken = std::mem::take(distribution);
            if let Distributing::Rules(ruled) = &mut taken {
                next = next.min(ruled.roll(&self.objects, now));
            }
            *self.objects[id as usize].distribution_mut().expect("it has one") = taken;
        }
        if self.time_stretches() {
            if let Some(times) = self.context.times_mut() {
                next = next.min(times.roll(&self.objects, now));
            }
        }
        self.stretch_next = next;
    }

    pub fn clear_statistics(&mut self) {
        for object in &mut self.objects {
            object.clear_statistics(self.time);
        }
        self.clear_stretches();
        self.context.clear_watches();
        self.context.clear_classes(self.time);
        self.statistics_since = self.time;
        self.start_periods();
    }

    /// Measures in periods of `length` from when statistics begin, each period's figures one
    /// sample, so one run gives a confidence interval from the spread between its periods (see
    /// `RunState::periods`). `None` or zero measures no periods. It is a setting, so Reset keeps
    /// it. Set during a run, periods start afresh from the current time. A period ends after
    /// every event at its end time, and costs reading every object's statistics once.
    pub fn set_measuring_period(&mut self, length: Option<SimTime>) {
        self.measuring_period = length.filter(|&length| length > SimTime::ZERO);
        if self.initialised {
            self.start_periods();
        }
    }

    pub fn measuring_period(&self) -> Option<SimTime> {
        self.measuring_period
    }

    /// Clears statistics by itself once every event at `warm_up` is done, as `advance_to` there
    /// and `clear_statistics` would, for a run nothing outside stops there, such as a live
    /// session's. Measuring periods begin then. `None` or zero warms nothing up. Set it before
    /// Init. Reset keeps it.
    pub fn set_warm_up(&mut self, warm_up: Option<SimTime>) {
        debug_assert!(!self.initialised, "a warm-up is set before Init");
        self.warm_up = warm_up.unwrap_or(SimTime::ZERO);
    }

    /// Starts measuring periods, or waits for the end of the warm-up, which is checked for as
    /// a period's end is, so it costs the per-event path nothing.
    fn start_periods(&mut self) {
        // Not `time < warm_up`: the clock may stand at the end with an event still due there.
        if self.statistics_since < self.warm_up {
            self.periods = None;
            self.period_end = self.warm_up;
            return;
        }
        self.periods = self.measuring_period.map(|length| Periods::new(length, self.time, self.statistics_at(self.time)));
        self.period_end = self.periods.as_ref().map_or(SimTime::MAX, Periods::end);
    }

    /// Ends the warm-up and completes every period that ends before `time`, or by `time` if
    /// `inclusive`.
    #[cold]
    fn close_periods(&mut self, time: SimTime, inclusive: bool) {
        while self.period_end < time || (inclusive && self.period_end == time) {
            if self.periods.is_none() {
                self.end_warm_up();
                continue;
            }
            let statistics = self.statistics_at(self.period_end);
            let Some(periods) = &mut self.periods else { return };
            periods.close(statistics);
            self.period_end = periods.end();
        }
    }

    /// Clears statistics as they stand at the end of the warm-up, which the run may already be
    /// past, with no event since.
    fn end_warm_up(&mut self) {
        let now = std::mem::replace(&mut self.time, self.warm_up);
        self.clear_statistics();
        self.time = now;
    }

    fn statistics_at(&self, time: SimTime) -> Vec<ObjectStatistics> {
        self.objects.iter().map(|object| object.report(time).statistics).collect()
    }

    /// Changes how long a Station works on each MU from now on. The MU in work keeps its time,
    /// and the next MU uses the new one. Reset returns to the configured process time. It
    /// schedules nothing, so it costs nothing per event.
    pub fn set_process_time(&mut self, id: u32, process_time: SimTime) -> Result<(), RunError> {
        self.change_process_time(id, process_time)?;
        // An observer of it is called as the run goes on.
        if self.observing.is_some() {
            self.look(self.context.occurrence_count());
        }
        Ok(())
    }

    /// As `set_process_time`, without looking for observers' calls: code's action, whose changes
    /// are looked at after its call.
    fn change_process_time(&mut self, id: u32, process_time: SimTime) -> Result<(), RunError> {
        match self.objects.get_mut(id as usize) {
            Some(object) if object.is_station() => {
                if let Some((now, _)) = object.process_times_mut() {
                    *now = process_time;
                }
                // A weighted object may weigh it.
                self.rank_successors();
                Ok(())
            }
            Some(_) => Err(RunError::NotAStation(id)),
            None => Err(RunError::UnknownObject(id)),
        }
    }

    /// The object's value of its own attribute (ADR 0044), if it has it.
    pub fn object_value(&self, object: u32, attribute: AttributeId) -> Option<f64> {
        self.context.object_values()?.get(object, attribute)
    }

    /// Sets an object's own attribute (ADR 0044) from now on: a number as the run holds it, or a
    /// text. Before Init too; Reset returns to the value it was configured with. It schedules
    /// nothing, so it costs nothing per event. Its observer is called as the run goes on.
    pub fn set_object_value(&mut self, object: u32, attribute: AttributeId, to: crate::attributes::SetTo) -> Result<(), RunError> {
        if object as usize >= self.objects.len() {
            return Err(RunError::UnknownObject(object));
        }
        if self.object_value(object, attribute).is_none() {
            return Err(RunError::NoAttribute { object, attribute });
        }
        let value = match to {
            crate::attributes::SetTo::Number(value) => Some(value),
            crate::attributes::SetTo::Text(text) => self.context.texts_mut().and_then(|texts| texts.value(&text)),
        };
        let value = value.filter(|value| value.is_finite()).ok_or(RunError::BadValue { object, attribute })?;
        if let Some(call) = self.change_object_value(object, attribute, value) {
            self.context.note(call);
        }
        Ok(())
    }

    /// Whether an attribute can be set to this: a finite number, or a text the run has or has room
    /// to add, with room to spare for those a run going back adds on its way.
    pub(crate) fn can_be(&self, to: &crate::attributes::SetTo) -> bool {
        match to {
            crate::attributes::SetTo::Number(value) => value.is_finite(),
            crate::attributes::SetTo::Text(text) => self.context.texts().is_some_and(|texts| texts.has_room_for(text)),
        }
    }

    /// Sets it, giving the call its observer makes for the change (ADR 0038), if any.
    fn change_object_value(&mut self, object: u32, attribute: AttributeId, value: f64) -> Option<HookCall> {
        let before = self.context.object_values_mut()?.set(object, attribute, value)?;
        if !self.observed {
            return None;
        }
        let observer = self.hook_table.as_ref()?.object_observer(object)?;
        crate::observers::object_value_changed(observer, object, attribute, before, value)
    }

    /// The run's tables (ADR 0044), if its model has any.
    pub fn tables(&self) -> Option<&crate::tables::Tables> {
        self.context.tables()
    }

    /// Changes a table by hand (ADR 0044), from now on: a change to the model, so it stays over
    /// Reset, unlike code's. Before Init too. It schedules nothing. Refused, it changes nothing.
    pub fn edit_table(&mut self, table: crate::tables::TableId, edit: &crate::tables::TableEdit) -> Result<(), RunError> {
        let (tables, texts) = self.context.tables_mut().ok_or_else(|| RunError::TableEdit("the model has no tables".to_string()))?;
        tables.edit(table, edit, texts).map_err(|error| RunError::TableEdit(error.reason))?;
        self.wake_sources();
        Ok(())
    }

    /// Queues an event now for each Source whose order list changed while it waited for an order, to
    /// look at it again (ADR 0044). Before Init none waits.
    fn wake_sources(&mut self) {
        let Some((tables, _)) = self.context.tables_mut() else { return };
        for source in tables.orders().take_woken() {
            self.push_event(self.time, EventType::OrderDue, source);
        }
    }

    /// Makes every table's rows as they are now, those code changed too, what Reset puts back.
    pub fn keep_tables(&mut self) {
        if let Some((tables, _)) = self.context.tables_mut() {
            tables.keep();
        }
    }

    /// Takes over the changes by hand that another run of the model, further on in the same way,
    /// was given to its tables: a live session going back keeps them. A cell may be the place of a
    /// text that run added, and its texts are this run's with those added since. `deleted` are the
    /// rows deleted by hand among those changes.
    pub(crate) fn adopt_tables(&mut self, tables: &crate::tables::Tables, texts: Option<&crate::attributes::Texts>, deleted: &[(TableId, u32)]) {
        if let Some((own, own_texts)) = self.context.tables_mut() {
            own.adopt(tables, deleted);
            if let (Some(own), Some(texts)) = (own_texts, texts) {
                *own = texts.clone();
            }
            self.wake_sources();
        }
    }

    pub(crate) fn texts(&self) -> Option<&crate::attributes::Texts> {
        self.context.texts()
    }

    /// Makes what changed during the run part of the default state, so Reset keeps it: each
    /// Station's process time, and objects' own attributes and tables (ADR 0044).
    pub fn keep_changes_as_default(&mut self) {
        self.keep_tables();
        if let Some(extras) = self.expectations.as_deref_mut() {
            if let Some(values) = self.context.object_values_mut() {
                values.keep();
                extras.objects = Some(values.clone());
            }
            // A value kept may be the place of a text the run added.
            extras.texts = self.context.texts().cloned();
        }
        for object in &mut self.objects {
            if let Some((now, configured)) = object.process_times_mut() {
                *configured = *now;
            }
        }
    }

    /// Sets time to 0, calls every object's init in id order and queues the first events.
    /// Nothing is processed yet, including events due at t=0.
    pub fn init(&mut self) -> Result<Vec<Occurrence>, RunError> {
        if self.initialised {
            return Err(RunError::AlreadyInitialised);
        }
        if let Some(error) = self.hook_error.take() {
            return Err(error);
        }
        self.set_context(self.starting_context());
        self.context.time = SimTime::ZERO;
        self.context.record(OccurrenceKind::RunInitialised);
        self.lifecycle(Lifecycle::BeforeInit)?;

        for index in 0..self.objects.len() {
            let id = index as u32;
            let object = &mut self.objects[index];
            object
                .set_random_seed(self.seed ^ self.streams[index].wrapping_mul(0x9E3779B97F4A7C15));
            let events = object.init(&mut self.context).map_err(|_| {
                self.context
                    .take_failure()
                    .unwrap_or(RunError::ObjectFailed {
                        object_id: id,
                        time: SimTime::ZERO,
                    })
            })?;
            for event in events {
                self.push_event(event.exec_time, event.eventtype, event.object_id);
            }
        }
        self.initialised = true;
        // The hooks on entry of MUs that came in during Init, then the one after it.
        if self.context.has_calls() {
            self.run_calls()?;
        }
        self.lifecycle(Lifecycle::AfterInit)?;
        // Observers call only at changes after Init.
        if let Some(observing) = self.observing.as_mut() {
            observing.settle(&self.objects);
        }
        self.observed = true;
        self.start_periods();
        Ok(self.take_occurrences())
    }

    /// Calls the model's hook at this moment of the run's life, if it has one, and whatever its
    /// actions set off.
    fn lifecycle(&mut self, moment: Lifecycle) -> Result<(), RunError> {
        if let Some(function) = self.hook_table.as_ref().and_then(|table| table.lifecycle(moment)) {
            self.context.note(HookCall { function, kind: CallKind::Lifecycle(moment) });
        }
        if self.context.has_calls() { self.run_calls() } else { Ok(()) }
    }

    /// Notes the calls of observers whose attributes changed since they last looked (ADR 0038),
    /// after a call of code or an intervention whose occurrences start at `start`: the objects in
    /// the order they changed, then the others. Cold: only a run with observed objects comes here.
    #[cold]
    #[inline(never)]
    fn look(&mut self, start: usize) {
        let (Some(observing), Some(table)) = (self.observing.as_mut(), self.hook_table.as_ref()) else { return };
        observing.order_after_code(start, self.context.occurrences_since(start));
        let context = &mut self.context;
        observing.look_after_code(table, &self.objects, &mut |call| context.note(call));
    }

    /// Every object whose values changed in the event on `object` is it or named by one of the
    /// event's occurrences, which observers rely on (ADR 0038).
    #[cfg(feature = "check-reports")]
    fn check_reports(&self, before: &[crate::observers::Values], object: u32, start: usize, event: &EventType) {
        let named: Vec<u32> = self.context.occurrences_since(start).iter().flat_map(|occurrence| occurrence.kind.objects()).flatten().collect();
        for (id, (before, after)) in before.iter().zip(self.objects.iter().map(crate::observers::Values::of)).enumerate() {
            let id = id as u32;
            assert!(*before == after || id == object || named.contains(&id), "{event:?} at object {object} changed object {id} ({:?}) from {before:?} to {after:?}, and no occurrence says so", self.objects[id as usize].kind());
        }
    }

    /// Where this event's occurrences will start, after dropping those recorded only for observers
    /// since the last event, by calls of code.
    #[cold]
    #[inline(never)]
    fn reports_start(&mut self) -> usize {
        self.drop_unkept();
        self.context.occurrence_count()
    }

    /// As `look`, after an event on `object` whose occurrences start at `start`: only at the
    /// observed objects among it and those its occurrences name, the rest of which go.
    #[cold]
    #[inline(never)]
    fn look_reported(&mut self, object: u32, start: usize) {
        let Some(observing) = self.observing.as_mut() else { return };
        observing.note_reported(object, self.context.occurrences_since(start));
        self.drop_unkept();
        let (Some(observing), Some(table)) = (self.observing.as_mut(), self.hook_table.as_ref()) else { return };
        let context = &mut self.context;
        observing.look_reported(table, &self.objects, &mut |call| context.note(call));
    }

    /// A timer user code started has come: its function is called.
    #[cold]
    #[inline(never)]
    fn timer(&mut self, function: HookFunction, data: u32) -> Result<(), RunError> {
        self.context.note(HookCall { function, kind: CallKind::Timer { data } });
        self.run_calls()
    }

    /// Makes the calls of user code noted so far, first noted first, and those they set off, each
    /// counting as an event at this time. A distribution's answer goes to its object at once. Kept
    /// apart from the per-event path, which a model without code never leaves.
    #[cold]
    #[inline(never)]
    fn run_calls(&mut self) -> Result<(), RunError> {
        let outcome = self.make_calls();
        // Stopped before a call, the calls not made yet wait for the run to go on.
        if outcome.is_err() && !(matches!(outcome, Err(RunError::Breakpoint(_))) && self.context.breaks_before()) {
            self.context.drop_calls();
        }
        outcome
    }

    fn make_calls(&mut self) -> Result<(), RunError> {
        let mut hit = None;
        while let Some(call) = self.context.next_call() {
            if !self.still_asks(&call) {
                continue;
            }
            if self.context.may_break() && self.context.breaks_at(&call) {
                if self.context.breaks_before() {
                    let function = self.hooks.as_ref().and_then(|hooks| hooks.function_name(call.function));
                    let hit = crate::hooks::BreakHit { call: call.clone(), time: self.time, function };
                    self.context.stop_before(call);
                    return Err(RunError::Breakpoint(Box::new(hit)));
                }
                if hit.is_none() {
                    hit = Some(call.clone());
                }
            }
            self.count_at_this_time()?;
            let Some(mut hooks) = self.hooks.take() else {
                continue;
            };
            let access = match call.kind {
                CallKind::Lifecycle(Lifecycle::BeforeReset) => Access::ReadOnly,
                CallKind::Lifecycle(Lifecycle::BeforeInit | Lifecycle::AfterReset) => Access::NotStarted,
                _ => Access::Running,
            };
            // Where the occurrences of what the call does begin, for observers.
            let start = self.context.occurrence_count();
            // A distribution's or a process time's decision is recorded with what the code read, if
            // the run keeps them.
            let decides = matches!(call.kind, CallKind::Distribution { .. } | CallKind::ProcessTime { .. });
            let noted = (decides && self.context.records_decisions()).then(Vec::new);
            let mut hook_run = HookRun { run: self, access, noted, actions: None, looked: 0 };
            let answer = hooks.call(&call, &mut hook_run);
            let noted = hook_run.noted.take();
            self.hooks = Some(hooks);
            let decision = answer.map_err(|HookError(message)| RunError::hook(&call, self.time, message))?;
            match &call.kind {
                CallKind::Distribution { object, mu } => {
                    let decision = decision.unwrap_or(Decision::Default);
                    if let Some(read) = noted {
                        self.record_code_decision(*object, mu, read, decision);
                    }
                    self.deliver(*object, mu.id, decision, &call)?;
                }
                CallKind::ProcessTime { object, mu } => {
                    let decision = decision.unwrap_or(Decision::Default);
                    if let Some(read) = noted {
                        self.record_code_time(*object, mu, read, decision);
                    }
                    self.deliver_time(*object, mu.id, decision, &call)?;
                }
                _ => {}
            }
            // Code that appended a row too many ends the run as it returns (ADR 0044).
            if self.context.has_failure() {
                if let Some(error) = self.context.take_failure() {
                    return Err(error);
                }
            }
            // What the call did may have changed what observers watch.
            if self.observing.is_some() {
                self.look(start);
            }
        }
        match hit {
            Some(call) => {
                let function = self.hooks.as_ref().and_then(|hooks| hooks.function_name(call.function));
                Err(RunError::Breakpoint(Box::new(crate::hooks::BreakHit { call, time: self.time, function })))
            }
            None => Ok(()),
        }
    }

    /// Where the run stops when user code is called, every call made by the event that made it
    /// done (`RunError::Breakpoint`). None by default. A clone keeps them, and Init and Reset drop
    /// them.
    pub fn set_breakpoints(&mut self, breakpoints: Vec<crate::hooks::Breakpoint>) {
        self.context.set_breakpoints(breakpoints);
    }

    /// Makes the calls a stop before a call left waiting, the call stopped before first, before
    /// anything else happens.
    fn resume_calls(&mut self) -> Result<(), RunError> {
        if !self.context.has_calls() {
            return Ok(());
        }
        // A change by hand may have set them off between two events, and what they do happens now.
        self.context.time = self.time;
        self.run_calls()
    }

    /// Makes breakpoints stop the run just before the call, rather than once the event that
    /// made it is done (spec issue 156, PR 3c): `pending_call` then gives the call, the run's
    /// state is what the code will see, and advancing again makes it and goes on. Init drops it.
    pub fn set_break_before(&mut self, before: bool) {
        self.context.set_break_before(before);
    }

    /// Where the MU goes next, by its plan or detour, if anywhere.
    pub fn next_destination_of(&self, mu: &crate::flows::MoveableUnit) -> Option<crate::flows::DestinationId> {
        Some(self.routing.next_destination(mu)).filter(|&destination| destination != crate::flows::NO_DESTINATION)
    }

    /// Stops the run before the next call of user code, whichever it is, once: a debugger's step
    /// (spec issue 156, PR 3c). Breakpoints still count that call.
    pub fn stop_at_next_call(&mut self) {
        self.context.stop_at_next_call();
    }

    /// The call the run stopped before.
    pub fn pending_call(&self) -> Option<&HookCall> {
        self.context.pending_call()
    }

    /// Makes the call the run stopped before, alone, as `function` if given, noting what the code
    /// read and did, and gives that, rather than going on: for a copy of a stopped run, which
    /// shows what the call does without the run going on (spec issue 156, PR 3c). A
    /// distribution's answer goes to its object as ever.
    pub fn make_pending_call(&mut self, function: Option<HookFunction>) -> Result<Option<crate::hooks::CallReport>, RunError> {
        let Some(mut call) = self.context.take_pending_call() else {
            return Ok(None);
        };
        if let Some(function) = function {
            call.function = function;
        }
        let Some(mut hooks) = self.hooks.take() else {
            return Ok(Some(crate::hooks::CallReport::default()));
        };
        let mut hook_run = HookRun { run: self, access: Access::Running, noted: Some(Vec::new()), actions: Some(Vec::new()), looked: 0 };
        let answer = hooks.call(&call, &mut hook_run);
        let read = hook_run.noted.take().unwrap_or_default();
        let actions = hook_run.actions.take().unwrap_or_default();
        self.hooks = Some(hooks);
        let decision = answer.map_err(|HookError(message)| RunError::hook(&call, self.time, message))?;
        let decision = match &call.kind {
            CallKind::Distribution { object, mu } => {
                let decision = decision.unwrap_or(Decision::Default);
                self.deliver(*object, mu.id, decision, &call)?;
                Some(decision)
            }
            CallKind::ProcessTime { object, mu } => {
                let decision = decision.unwrap_or(Decision::Default);
                self.deliver_time(*object, mu.id, decision, &call)?;
                Some(decision)
            }
            _ => None,
        };
        if let Some(error) = self.context.take_failure() {
            return Err(error);
        }
        Ok(Some(crate::hooks::CallReport { decision, read, actions }))
    }

    /// Records a distribution hook's answer for the MU, with what the code read (the decision
    /// record, ADR 0030).
    fn record_code_decision(&mut self, object: u32, mu: &crate::flows::MoveableUnit, read: Vec<crate::decisions::Read>, decision: Decision) {
        use crate::decisions::{Answer, DecidedBy, RecordedDecision};
        let answer = match decision {
            Decision::Successor(to) => Answer::Successor(to),
            Decision::Hold => Answer::Hold,
            Decision::Default => Answer::OwnStrategy,
            // Refused as it is delivered.
            Decision::Time(time) => Answer::Time(time),
        };
        let step = self.routing.next_destination(mu);
        let decision = RecordedDecision { object, mu: mu.id, kind: mu.kind(), step, by: DecidedBy::Code, line: None, read, answer };
        self.context.record_decision(decision);
    }

    /// Records code's answer to how long the MU is worked on (ADR 0044), as `record_code_decision`
    /// does a distribution's.
    fn record_code_time(&mut self, object: u32, mu: &crate::flows::MoveableUnit, read: Vec<crate::decisions::Read>, decision: Decision) {
        use crate::decisions::{Answer, DecidedBy, RecordedDecision};
        let answer = match decision {
            Decision::Time(time) => Answer::Time(time),
            _ => Answer::OwnTime(self.objects[object as usize].process_time().unwrap_or(SimTime::ZERO)),
        };
        let step = self.routing.next_destination(mu);
        self.context.record_decision(RecordedDecision { object, mu: mu.id, kind: mu.kind(), step, by: DecidedBy::ProcessTimeCode, line: None, read, answer });
    }

    /// Whether the call is still to be made: one asking a process time (ADR 0044) isn't where the
    /// Station took the MU as a part or an Indexing table took it, or where a call made since has
    /// moved the MU on.
    fn still_asks(&self, call: &HookCall) -> bool {
        match &call.kind {
            CallKind::ProcessTime { object, mu } => self.objects.get(*object as usize).is_some_and(|object| object.awaits_process_time(mu.id)),
            _ => true,
        }
    }

    /// Has the Station work on the MU for the time code answered (ADR 0044), unless code moved the
    /// MU on as it was asked.
    fn deliver_time(&mut self, object: u32, mu: u32, decision: Decision, call: &HookCall) -> Result<(), RunError> {
        match decision {
            Decision::Default => {}
            Decision::Time(time) => {
                if self.still_asks(call) {
                    self.objects[object as usize].give_process_time(mu, time, &mut self.context);
                    self.queue_scheduled();
                }
            }
            Decision::Successor(_) | Decision::Hold => return Err(RunError::hook(call, self.time, "it answered where the MU goes, not how long it is worked on".to_string())),
        }
        Ok(())
    }

    /// Counts one more thing happening at this time, refusing once too many have.
    fn count_at_this_time(&mut self) -> Result<(), RunError> {
        if self.time != self.counted_time {
            self.counted_time = self.time;
            self.events_at_this_time = 0;
        }
        if self.events_at_this_time >= ZERO_TIME_EVENT_LIMIT {
            return Err(RunError::ZeroTimeLoop { time: self.time });
        }
        self.events_at_this_time += 1;
        Ok(())
    }

    /// Hands a distribution hook's answer to its object, which tries to pass the MU on at once.
    fn deliver(&mut self, object: u32, mu: u32, decision: Decision, call: &HookCall) -> Result<(), RunError> {
        let Some(target) = self.objects.get_mut(object as usize) else {
            return Err(RunError::UnknownObject(object));
        };
        if let Decision::Successor(to) = decision {
            if !target.successor_ids().contains(&to) {
                return Err(RunError::hook(call, self.time, format!("it chose object {to}, which isn't a successor of object {object}")));
            }
        }
        if let Decision::Time(_) = decision {
            return Err(RunError::hook(call, self.time, "it answered a time, not where the MU goes".to_string()));
        }
        if let Some(Distributing::Code(coded)) = target.distribution_mut() {
            coded.decide(mu, decision);
        }
        self.execute_now(object, EventType::Decided)
    }

    /// Has the object handle the event at once, at the current time, outside the queue.
    fn execute_now(&mut self, object_id: u32, eventtype: EventType) -> Result<(), RunError> {
        let index = object_id as usize;
        if index >= self.objects.len() {
            return Err(RunError::UnknownObject(object_id));
        }
        let (before, from_object) = self.objects.split_at_mut(index);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let outcome = object[0].execute_event(&mut self.context, &eventtype, &mut others);
        self.queue_scheduled();
        outcome.map_err(|_| {
            self.context
                .take_failure()
                .unwrap_or(RunError::ObjectFailed {
                    object_id,
                    time: self.time,
                })
        })
    }

    /// Queues the events scheduled through the context since it was last emptied.
    fn queue_scheduled(&mut self) {
        let mut scheduled = self.context.take_scheduled();
        for new_event in scheduled.drain(..) {
            self.push_event(self.time + new_event.exec_time, new_event.eventtype, new_event.object_id);
        }
        self.context.return_scheduled(scheduled);
    }

    /// The decision record's decisions since they were last taken (ADR 0030), in the order of the
    /// `Decided` occurrences that stand for them: each holds what it read and its answer. A run
    /// keeps them only while its recording names `OccurrenceType::Decided`.
    pub fn take_decisions(&mut self) -> Vec<crate::decisions::RecordedDecision> {
        self.context.take_decisions()
    }

    /// User code's log lines since they were last taken, in the order they were logged. A run
    /// keeps them only while its recording names `OccurrenceType::Logged`.
    pub fn take_log_lines(&mut self) -> Vec<crate::hooks::LoggedLine> {
        self.context.take_log_lines()
    }

    /// The object holding the MU, if it is in the run: where it was made, moved last, or held from
    /// Init. A table every move writes keeps it (`MuLocations`), so this costs no search.
    pub fn location_of(&self, mu: u32) -> Option<u32> {
        self.context.location_of(mu)
    }

    /// Processes the next event, if there is one.
    pub fn step(&mut self) -> Result<Vec<Occurrence>, AdvanceFailure> {
        let outcome = self.require_initialised().and_then(|()| self.resume_calls()).and_then(|()| self.process_next());
        self.hand_over(outcome).map(|((), occurrences)| occurrences)
    }

    /// Processes every event up to and including `until`, and leaves the clock there.
    pub fn advance_to(&mut self, until: SimTime) -> Result<Vec<Occurrence>, AdvanceFailure> {
        self.advance_bounded(until, usize::MAX).map(|advance| advance.occurrences)
    }

    /// Does what `advance_to` does, but processes at most `max_events` events. If that leaves
    /// events due by `until`, the clock stays at the last one processed, and advancing again
    /// continues exactly as if this had not been split up.
    pub fn advance_bounded(&mut self, until: SimTime, max_events: usize) -> Result<BoundedAdvance, AdvanceFailure> {
        let outcome = self.require_initialised().and_then(|()| self.resume_calls()).and_then(|()| self.process_up_to(until, max_events));
        self.hand_over(outcome).map(|(reached, occurrences)| BoundedAdvance { occurrences, reached })
    }

    /// Processes at most `max_events` events, however far apart in time they are, and leaves the
    /// clock at the last one. Advancing again continues exactly as if this had not been split up.
    pub fn advance_events(&mut self, max_events: usize) -> Result<Vec<Occurrence>, AdvanceFailure> {
        let outcome = self.require_initialised().and_then(|()| self.resume_calls()).and_then(|()| {
            for _ in 0..max_events {
                if self.queue.is_empty() {
                    break;
                }
                self.process_next()?;
            }
            Ok(())
        });
        self.hand_over(outcome).map(|((), occurrences)| occurrences)
    }

    /// Hands over whatever has been recorded and not yet returned. Only an advance cut short by
    /// a panic leaves anything behind.
    pub(crate) fn take_recorded(&mut self) -> Vec<Occurrence> {
        self.take_occurrences()
    }

    /// About how much memory a clone of this run takes.
    pub(crate) fn checkpoint_bytes(&self) -> u64 {
        const PER_OBJECT_ON_THE_HEAP: usize = 64;
        // A Buffer's MUs are the one thing whose size isn't known from the model.
        let in_buffers: usize = self.objects.iter().map(|object| if let ModelObject::Buffer(buffer) = object { buffer.content_bytes() } else { 0 }).sum();
        let objects = self.objects.len() * (size_of::<ModelObject>() + PER_OBJECT_ON_THE_HEAP) + in_buffers;
        let periods = self.periods.as_ref().map_or(0, Periods::bytes);
        let loads = self.context.loads().map_or(0, crate::loads::Loads::bytes) + self.context.values().map_or(0, crate::attributes::MuValues::bytes) + self.context.object_values().map_or(0, crate::attributes::ObjectValues::bytes) + self.context.tables().map_or(0, crate::tables::Tables::bytes) + self.context.files().map_or(0, crate::files::RunFiles::bytes);
        let observing = self.observing.as_ref().map_or(0, |observing| observing.bytes());
        (size_of::<SimulationRun>()
            + objects
            + periods
            + loads
            + observing
            + self.queue.len() * size_of::<ScheduledEvent>()) as u64
    }

    /// Hands over everything an advance recorded, however it ended.
    fn hand_over<T>(&mut self, outcome: Result<T, RunError>) -> Result<(T, Vec<Occurrence>), AdvanceFailure> {
        let occurrences = self.take_occurrences();
        match outcome {
            Ok(value) => Ok((value, occurrences)),
            Err(error) => Err(AdvanceFailure { error, occurrences }),
        }
    }

    /// Returns every object to its default state, ready for a new run. Objects stay in the model.
    ///
    /// With user code, the hook before Reset sees the run that ended, the code's memory is cleared,
    /// and the hook after Reset sees the default state. Reset can't fail, so a failure of either
    /// is what the next Init reports.
    pub fn reset(&mut self) {
        self.hook_error = None;
        if self.hooks.is_some() {
            if let Err(error) = self.lifecycle(Lifecycle::BeforeReset) {
                self.hook_error = Some(error);
            }
        }
        for object in &mut self.objects {
            object.reset();
            if let Some(Distributing::Code(coded)) = object.distribution_mut() {
                coded.forget();
            }
        }
        self.queue.clear();
        self.time = SimTime::ZERO;
        self.next_seq = 0;
        self.counted_time = SimTime::ZERO;
        self.events_at_this_time = 0;
        self.initialised = false;
        self.observed = false;
        if let Some(observing) = &mut self.observing {
            observing.sleep();
        }
        self.statistics_since = SimTime::ZERO;
        self.periods = None;
        self.period_end = SimTime::MAX;
        self.clear_stretches();
        self.reset_tables();
        if let (Some(files), Some(extras)) = (self.context.files(), self.expectations.as_deref_mut()) {
            extras.files = Some(Box::new(files.at_reset()));
        }
        self.set_context(self.default_context());
        self.rank_successors();
        if let Some(hooks) = &mut self.hooks {
            hooks.clear();
            if let Err(error) = self.lifecycle(Lifecycle::AfterReset) {
                self.hook_error.get_or_insert(error);
            }
        }
    }

    /// Has the run begin again with its tables as Reset leaves them (ADR 0044): changes by hand
    /// stay, and those by code only in a table that isn't reset, or that were kept, with the texts
    /// they may be the places of.
    fn reset_tables(&mut self) {
        let (Some(tables), Some(extras)) = (self.context.tables(), self.expectations.as_deref_mut()) else { return };
        let tables = tables.at_reset();
        if tables.has_own_rows() {
            extras.texts = self.context.texts().cloned();
        }
        extras.tables = Some(tables);
    }

    /// Queues an event from outside the model at a given simulation time.
    pub fn schedule_event(&mut self, at: SimTime, eventtype: EventType, object_id: u32) -> Result<(), RunError> {
        self.require_initialised()?;
        if at < self.time {
            return Err(RunError::EventInThePast);
        }
        self.push_event(at, eventtype, object_id);
        Ok(())
    }

    pub fn time(&self) -> SimTime {
        self.time
    }

    pub fn is_initialised(&self) -> bool {
        self.initialised
    }

    /// How many events this run has processed since Init, stale ones included. Worked out from
    /// the sequence counter, so counting costs the per-event path nothing.
    pub fn events_processed(&self) -> u64 {
        self.next_seq - self.queue.len() as u64
    }

    pub fn next_event_time(&self) -> Option<SimTime> {
        self.queue.peek().map(|scheduled| scheduled.time)
    }

    pub fn state(&self) -> RunState {
        RunState {
            time: self.time,
            initialised: self.initialised,
            statistics_since: self.statistics_since,
            objects: self.objects.iter().map(|object| object.report(self.time)).collect(),
            periods: self.periods.as_ref().map(Periods::report),
            watches: self.context.watch_states(),
            loads: self
                .context
                .loads()
                .map_or_else(Vec::new, crate::loads::Loads::report),
            attributes: self.context.values().map_or_else(Vec::new, crate::attributes::MuValues::report),
            object_attributes: self.context.object_values().map_or_else(Vec::new, crate::attributes::ObjectValues::report),
            tables: self.context.tables().map_or_else(Vec::new, crate::tables::Tables::report),
            orders: self.context.tables().map_or_else(Vec::new, crate::tables::Tables::report_orders),
            added_texts: self.context.texts().map_or_else(Vec::new, crate::attributes::Texts::added),
            mu_classes: self.context.classes().map_or_else(Vec::new, |classes| classes.report(self.time)),
        }
    }

    pub fn objects(&self) -> &[ModelObject] {
        &self.objects
    }

    pub fn object(&self, id: u32) -> Option<&ModelObject> {
        self.objects.get(id as usize)
    }

    fn require_initialised(&self) -> Result<(), RunError> {
        if self.initialised {
            Ok(())
        } else {
            Err(RunError::NotInitialised)
        }
    }

    fn push_event(&mut self, time: SimTime, eventtype: EventType, object_id: u32) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.queue.push(ScheduledEvent { time, seq, object_id, eventtype });
    }

    /// Returns whether the clock reached `until`, which it does once no event is due by then.
    fn process_up_to(&mut self, until: SimTime, max_events: usize) -> Result<bool, RunError> {
        for _ in 0..max_events {
            if !self.has_event_by(until) {
                break;
            }
            self.process_next()?;
        }
        if self.has_event_by(until) {
            return Ok(false);
        }
        if until > crate::flows::TIME_LIMIT {
            return Err(RunError::BeyondTimeLimit { time: until });
        }
        if until > self.time {
            self.time = until;
        }
        if self.time >= self.period_end {
            self.close_periods(self.time, true);
        }
        Ok(true)
    }

    fn has_event_by(&self, time: SimTime) -> bool {
        self.next_event_time().is_some_and(|next| next <= time)
    }

    /// Processes the next event, unless that would be too many without time moving. The
    /// event then stays queued, so a run in a zero-time loop keeps refusing until Reset.
    fn process_next(&mut self) -> Result<(), RunError> {
        let Some(time) = self.next_event_time() else {
            return Ok(());
        };
        if time > self.period_end {
            self.close_periods(time, false);
        }
        if time != self.counted_time {
            if time > crate::flows::TIME_LIMIT {
                return Err(RunError::BeyondTimeLimit { time });
            }
            self.counted_time = time;
            self.events_at_this_time = 0;
        }
        if self.events_at_this_time >= ZERO_TIME_EVENT_LIMIT {
            return Err(RunError::ZeroTimeLoop { time });
        }
        self.events_at_this_time += 1;
        match self.queue.pop() {
            Some(scheduled) => self.process(scheduled),
            None => Ok(()),
        }
    }

    /// Why the object failed: what it said, or that it couldn't handle its event. Cold, so the
    /// per-event path stays as it was.
    #[cold]
    #[inline(never)]
    fn failure(&mut self, object_id: u32) -> RunError {
        self.context
            .take_failure()
            .unwrap_or(RunError::ObjectFailed {
                object_id,
                time: self.time,
            })
    }

    fn process(&mut self, event: ScheduledEvent) -> Result<(), RunError> {
        if event.time >= self.stretch_next {
            self.roll_stretches(event.time);
        }
        self.time = event.time;
        self.context.time = self.time;
        self.context.seq = event.seq;
        log::info!("At {}s: seq={} obj={} event={:?}", self.time, event.seq, event.object_id, event.eventtype);

        let index = event.object_id as usize;
        if index >= self.objects.len() {
            // A timer is queued for no object, so the check every event makes finds it too.
            return match event.eventtype {
                EventType::Timer { function, data } => self.timer(function, data),
                // A line of the event before read a table's cell without a value.
                _ => Err(self.context.take_failure().unwrap_or(RunError::UnknownObject(event.object_id))),
            };
        }
        // A run with observed objects takes a path of its own, so the others pay one check.
        if self.observing.is_some() || cfg!(feature = "check-reports") {
            return self.process_observed(event, index);
        }
        let (before, from_object) = self.objects.split_at_mut(index);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let outcome = object[0].execute_event(&mut self.context, &event.eventtype, &mut others);
        // Taken out and handed back, so the list keeps its memory from event to event.
        let mut scheduled = self.context.take_scheduled();
        if outcome.is_err() {
            self.context.return_scheduled(scheduled);
            return Err(self.failure(event.object_id));
        }
        for new_event in scheduled.drain(..) {
            self.push_event(self.time + new_event.exec_time, new_event.eventtype, new_event.object_id);
        }
        self.context.return_scheduled(scheduled);
        if self.context.has_calls() {
            return self.run_calls();
        }
        Ok(())
    }

    /// As the end of `process`, in a run with observed objects: the event's occurrences tell
    /// which of them to look at again (ADR 0038). Cold, so the per-event path of other runs stays
    /// as it was.
    #[cold]
    #[inline(never)]
    fn process_observed(&mut self, event: ScheduledEvent, index: usize) -> Result<(), RunError> {
        let start = self.reports_start();
        #[cfg(feature = "check-reports")]
        let values: Vec<crate::observers::Values> = self.objects.iter().map(crate::observers::Values::of).collect();
        let (before, from_object) = self.objects.split_at_mut(index);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let outcome = object[0].execute_event(&mut self.context, &event.eventtype, &mut others);
        if outcome.is_err() {
            let scheduled = self.context.take_scheduled();
            self.context.return_scheduled(scheduled);
            return Err(self.failure(event.object_id));
        }
        #[cfg(feature = "check-reports")]
        self.check_reports(&values, event.object_id, start, &event.eventtype);
        self.queue_scheduled();
        if self.observing.is_some() {
            self.look_reported(event.object_id, start);
        }
        if self.context.has_calls() {
            return self.run_calls();
        }
        Ok(())
    }
}

/// What a call of user code may do to the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Before Reset: read and log only.
    ReadOnly,
    /// Before Init and after Reset, when objects haven't started: read, set values and start
    /// timers, but not move MUs or interrupt objects.
    NotStarted,
    Running,
}

fn no_files() -> TableError {
    Refusal::new("this run was given no folder for code's files").into()
}

fn no_tables() -> TableError {
    Refusal::new("the model has no tables").into()
}

/// The run, as user code sees it during a call (ADR 0029): it reads any object, and changes the
/// run only through these actions, each carried out by the engine's own code, or refused with a
/// reason the code is given.
pub struct HookRun<'a> {
    run: &'a mut SimulationRun,
    access: Access,
    /// What a distribution's code read, while the run keeps the decision record, or any call's
    /// while a debugger watches it: `None` otherwise.
    noted: Option<Vec<crate::decisions::Read>>,
    /// What the code did, while a debugger watches the call.
    actions: Option<Vec<crate::hooks::ActionTaken>>,
    /// How many cells the functions that go through a table's rows looked at or moved (`take_looked`).
    looked: u64,
}

impl HookRun<'_> {
    /// The simulation time now.
    pub fn time(&self) -> SimTime {
        self.run.time
    }

    pub fn object_count(&self) -> u32 {
        self.run.objects.len() as u32
    }

    pub fn object(&self, id: u32) -> Option<&ModelObject> {
        self.run.objects.get(id as usize)
    }

    /// The run, to read, for a debugger stopped inside the call (spec issue 156, PR 3c-2).
    pub fn simulation(&self) -> &SimulationRun {
        self.run
    }

    /// Stops the run before the next call of code, once this call and what it sets off are done:
    /// a debugger's step that left the call (spec issue 156, PR 3c-2).
    pub fn stop_at_next_call(&mut self) {
        self.run.context.stop_at_next_call();
    }

    /// Replaces where the run stops before calls of code, for a debugger stopped inside a call
    /// (spec issue 156, PR 3c-2).
    pub fn set_breakpoints(&mut self, breakpoints: Vec<crate::hooks::Breakpoint>) {
        self.run.context.set_breakpoints(breakpoints);
    }

    /// Whether the run keeps log lines (`log`), so code's host builds one only when needed.
    pub fn keeps_log_lines(&self) -> bool {
        self.run.context.keeps_log_lines()
    }

    /// Keeps a line the code logged, at the time now, while the run keeps them.
    pub fn log(&mut self, object: Option<u32>, function: &str, message: &str) {
        if self.run.context.keeps_log_lines() {
            let line = crate::hooks::LoggedLine { time: self.run.time, object, function: function.to_string(), message: message.to_string() };
            self.run.context.keep_log_line(line);
        }
    }

    /// The run's seed, from which code's random numbers come, as every object's do (ADR 0012).
    pub fn seed(&self) -> u64 {
        self.run.seed
    }

    /// The object's stream, which with the seed gives its random numbers (ADR 0012).
    pub fn stream(&self, id: u32) -> Option<u64> {
        self.run.streams.get(id as usize).copied()
    }

    /// The object's whole state now, as `SimulationRun::state` gives it.
    pub fn state(&self, id: u32) -> Option<ObjectState> {
        self.object(id).map(|object| object.report(self.run.time))
    }

    /// How many MUs the object holds and what it is doing, as `state` gives them, without building
    /// its whole state, which code's reads did at a cost of most of a model's run time.
    pub fn glance(&self, id: u32) -> Option<crate::Glance> {
        self.object(id).map(|object| object.glance())
    }

    /// The MU at `index` of the object's contents, as `state` gives them.
    pub fn held_mu(&self, id: u32, index: usize) -> Option<&crate::flows::MoveableUnit> {
        self.object(id)?.held_mu(index)
    }

    /// The object's statistics now, as `state` gives them.
    pub fn statistics(&self, id: u32) -> Option<crate::statistics::ObjectStatistics> {
        self.object(id).map(|object| object.statistics_now(self.run.time))
    }

    /// Whether what the code reads goes into the decision record: during a distribution's call
    /// while the run keeps the record (ADR 0030). The code's host notes each figure it reads then.
    pub fn notes_reads(&self) -> bool {
        self.noted.is_some()
    }

    /// Notes something the code read, with what it found, for the decision record of the
    /// distribution being asked. Does nothing unless `notes_reads`.
    pub fn note_read(&mut self, what: crate::decisions::Readout) {
        if let Some(noted) = &mut self.noted {
            noted.push(crate::decisions::Read { line: None, what });
        }
    }

    /// What the code did through the run, each with why it was refused, while a debugger watches
    /// the call (spec issue 156, PR 3c).
    fn note_action<T, E: std::fmt::Display>(&mut self, action: crate::hooks::Action, done: &Result<T, E>) {
        if let Some(actions) = &mut self.actions {
            actions.push(crate::hooks::ActionTaken { action, refused: done.as_ref().err().map(E::to_string) });
        }
    }

    pub fn move_mu(&mut self, mu: u32, to: u32) -> Result<(), Refusal> {
        let done = self.move_mu_unnoted(mu, to);
        self.note_action(crate::hooks::Action::MoveMu { mu, to }, &done);
        done
    }

    pub fn place_mu(&mut self, mu: u32, to: u32, at: f64, point: crate::hooks::TriggerPoint) -> Result<(), Refusal> {
        let done = self.place_mu_unnoted(mu, to, at, point);
        self.note_action(crate::hooks::Action::PlaceMu { mu, to, at, point }, &done);
        done
    }

    pub fn set_process_time(&mut self, object: u32, process_time: SimTime) -> Result<(), Refusal> {
        let done = self.set_process_time_unnoted(object, process_time);
        self.note_action(crate::hooks::Action::SetProcessTime { object, process_time }, &done);
        done
    }

    pub fn set_work_time(&mut self, object: u32, mu: u32, work: SimTime) -> Result<(), Refusal> {
        let done = self.set_work_time_unnoted(object, mu, work);
        self.note_action(crate::hooks::Action::SetWorkTime { object, mu, work }, &done);
        done
    }

    pub fn pause(&mut self, object: u32, on: bool) -> Result<(), Refusal> {
        let done = self.pause_unnoted(object, on);
        self.note_action(crate::hooks::Action::Pause { object, on }, &done);
        done
    }

    pub fn stop(&mut self, object: u32, on: bool) -> Result<(), Refusal> {
        let done = self.stop_unnoted(object, on);
        self.note_action(crate::hooks::Action::Stop { object, on }, &done);
        done
    }

    pub fn call_at(&mut self, after: SimTime, function: HookFunction, data: u32) -> Result<(), Refusal> {
        let done = self.call_at_unnoted(after, function, data);
        self.note_action(crate::hooks::Action::CallAt { after, function, data }, &done);
        done
    }

    /// The MU's value of an attribute, if it is in the run and its class has it (ADR 0036).
    pub fn mu_value(&self, mu: u32, attribute: crate::attributes::AttributeId) -> Option<f64> {
        self.run.context.mu_value(mu, attribute)
    }

    /// The object's value of its own attribute, if it has it (ADR 0044).
    pub fn object_value(&self, object: u32, attribute: AttributeId) -> Option<f64> {
        self.run.object_value(object, attribute)
    }

    /// Sets an object's own attribute (ADR 0044), before Init and after Reset too.
    pub fn set_object_value(&mut self, object: u32, attribute: AttributeId, value: f64) -> Result<(), Refusal> {
        let done = self.set_object_value_unnoted(object, attribute, value);
        self.note_action(crate::hooks::Action::SetObjectValue { object, attribute, value }, &done);
        done
    }

    /// The text a `String` attribute's value is the place of.
    pub fn text(&self, value: f64) -> Option<&str> {
        self.run.context.texts()?.text(value)
    }

    /// The value a text has, if the run has the text: only asked, so it adds none.
    pub fn find_text(&self, text: &str) -> Option<f64> {
        self.run.context.texts()?.find(text)
    }

    /// The value a text has, which the run keeps from now on if it is new.
    pub fn text_value(&mut self, text: &str) -> Result<f64, Refusal> {
        self.allow(false)?;
        let texts = self.run.context.texts_mut().ok_or_else(|| Refusal::new("the model has no text attributes"))?;
        texts.value(text).ok_or_else(|| Refusal::new(format!("the run has set {} texts its model doesn't have: a text attribute is for a few words, not a new one for every MU", crate::attributes::ADDED_TEXTS_LIMIT)))
    }

    /// The model's tables with their rows now (ADR 0044), if it has any.
    pub fn tables(&self) -> Option<&crate::tables::Tables> {
        self.run.context.tables()
    }

    /// The rows of a table now.
    pub fn table(&self, table: TableId) -> Option<&crate::tables::Contents> {
        self.run.context.tables()?.get(table)
    }

    /// Reads a table's cell, `None` where it is empty or there is none, noting it for the decision
    /// record while something keeps what the code reads.
    pub fn cell(&mut self, table: TableId, column: u32, row: u32) -> Option<f64> {
        let value = self.table(table)?.cell(column, row)?;
        if self.notes_reads() {
            self.note_read(crate::decisions::Readout::Cell { table, column, row, value });
        }
        Some(value)
    }

    /// Sets a cell of a table (ADR 0044), before Init and after Reset too, `tables::EMPTY` emptying
    /// it. Refused where its value doesn't fit its column's type, or another row has it as its entry
    /// in the row index.
    pub fn set_cell(&mut self, table: TableId, column: u32, row: u32, value: f64) -> Result<(), TableError> {
        let done = self.change_table(|tables, texts| tables.set_cell(table, column, row, value, texts));
        self.note_action(crate::hooks::Action::SetCell { table, column, row, value }, &done);
        done
    }

    /// Appends a row to a table, one value for each column, refused as `set_cell` is. One more than
    /// the table may have ends the run once this call returns.
    pub fn append_row(&mut self, table: TableId, values: &[f64]) -> Result<(), TableError> {
        let done = self.add_to_table(table, |tables, texts| tables.insert(table, None, values.len() as u32, values, texts));
        if self.actions.is_some() {
            self.note_action(crate::hooks::Action::AppendRow { table, values: values.to_vec() }, &done);
        }
        done
    }

    /// Inserts rows before a row of a table, or after its last with none (ADR 0047), `values` holding
    /// one row of `width` after another, a value for each column. All are inserted or, as `append_row`
    /// is refused, none.
    pub fn insert_rows(&mut self, table: TableId, before: Option<u32>, width: u32, values: &[f64]) -> Result<(), TableError> {
        self.looked += values.len() as u64;
        let done = self.add_to_table(table, |tables, texts| tables.insert(table, before, width, values, texts));
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::Insert { rows: (values.len() as u32).checked_div(width).unwrap_or(0), before } }, &done);
        done
    }

    /// Appends the rows of the table `from`, whose columns have the same types in the same order.
    pub fn copy_rows(&mut self, table: TableId, from: TableId) -> Result<(), TableError> {
        self.looked += self.table(from).map_or(0, |rows| u64::from(rows.rows()) * u64::from(rows.columns()));
        let done = self.add_to_table(table, |tables, texts| tables.copy_rows(from, table, texts));
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::CopyRows(from) }, &done);
        done
    }

    /// Deletes a row of a table, those after it moving up by one.
    pub fn delete_row(&mut self, table: TableId, row: u32) -> Result<(), TableError> {
        let done = self.change_table(|tables, _| tables.delete(table, row));
        self.note_action(crate::hooks::Action::DeleteRow { table, row }, &done);
        done
    }

    /// Deletes these rows of a table, in any order, one named twice once: all of them, or none if the
    /// table lacks one.
    pub fn delete_rows(&mut self, table: TableId, rows: Vec<u32>) -> Result<(), TableError> {
        let count = rows.len() as u32;
        self.look_at_all(table, 1);
        let done = self.change_table(|tables, _| tables.delete_all(table, rows));
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::Delete(count) }, &done);
        done
    }

    /// Deletes every row of a table.
    pub fn clear_table(&mut self, table: TableId) -> Result<(), TableError> {
        let done = self.change_table(|tables, _| tables.clear(table));
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::Clear }, &done);
        done
    }

    /// Sorts a table's rows by these columns, the first deciding before the second (`search::order`).
    /// `object_name` names an object, by which a column of them is sorted.
    pub fn sort_table<'n>(&mut self, table: TableId, by: &[SortBy<'_>], object_name: &dyn Fn(u32) -> Option<&'n str>) -> Result<(), TableError> {
        // About as many comparisons as a sort makes of each row.
        self.look_at_all(table, 16);
        let done = self.change_table(|tables, texts| tables.sort(table, by, texts, object_name));
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::Sort(by.len() as u32) }, &done);
        done
    }

    /// Deletes a table's first row, or its last, and gives its cells, `None` where it has no row.
    pub fn take_row(&mut self, table: TableId, last: bool) -> Result<Option<Vec<f64>>, TableError> {
        let mut taken = None;
        let done = self.change_table(|tables, _| {
            taken = tables.take(table, last)?;
            Ok(())
        });
        self.note_action(crate::hooks::Action::ChangeTable { table, change: if last { TableChange::TakeLast } else { TableChange::TakeFirst } }, &done);
        done.map(|()| taken)
    }

    /// Gives a table its class's rows again, or none if its class has none.
    pub fn restore_table(&mut self, table: TableId) -> Result<(), TableError> {
        let done = self.change_table(|tables, _| tables.restore(table));
        self.note_action(crate::hooks::Action::RestoreTable { table }, &done);
        done
    }

    /// Replaces a table's rows with those of a CSV file (ADR 0047), or of the one the table remembers.
    /// The run reads a file once until Reset, and what it wrote itself it reads back.
    pub fn read_csv(&mut self, table: TableId, file: Option<&str>) -> Result<(), TableError> {
        let done = self.read_csv_unnoted(table, file);
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::ReadCsv(file.map(Arc::from)) }, &done);
        done
    }

    fn read_csv_unnoted(&mut self, table: TableId, file: Option<&str>) -> Result<(), TableError> {
        self.allow(false)?;
        let (file, _) = self.csv_of(table, file)?;
        let files = self.run.context.files_mut().ok_or_else(no_files)?;
        let (form, content) = (files.form()?, files.content(&file)?);
        self.looked += content.bytes().len() as u64;
        let cells = form.rows(table, content.bytes()).map_err(|why| TableError::new(TableErrorKind::BadFile, format!("{file}{why}")))?;
        let (_, mut texts) = self.run.context.tables_mut().ok_or_else(no_tables)?;
        let values = cells.iter().map(|cell| match cell {
            SetTo::Number(value) => Ok(*value),
            SetTo::Text(text) => texts.as_deref_mut().and_then(|texts| texts.value(text)).ok_or_else(|| TableError::new(TableErrorKind::BadFile, format!("{file}: the run has no room for the text \"{text}\""))),
        });
        let values = values.collect::<Result<Vec<f64>, TableError>>()?;
        self.add_to_table(table, |tables, texts| tables.read_rows(table, &values, texts)).map_err(|error| match error.kind {
            // What is wrong with a row is wrong with the file it came from.
            TableErrorKind::Other => error,
            _ => TableError::new(TableErrorKind::BadFile, format!("{file}: {}", error.reason)),
        })
    }

    /// Writes a table's rows into a CSV file (ADR 0047), or into the one the table remembers: at once
    /// for the run, which reads them back from now on, and on the disk once whoever advances the run
    /// has taken them (`SimulationRun::take_written_files`). It changes nothing in the model, so the
    /// hook before Reset may do it too. Gives what the Log is to say, if anything.
    pub fn write_csv(&mut self, table: TableId, file: Option<&str>) -> Result<Option<String>, TableError> {
        let done = self.write_csv_unnoted(table, file);
        self.note_action(crate::hooks::Action::ChangeTable { table, change: TableChange::WriteCsv(file.map(Arc::from)) }, &done);
        done
    }

    fn write_csv_unnoted(&mut self, table: TableId, file: Option<&str>) -> Result<Option<String>, TableError> {
        let (file, writes) = self.csv_of(table, file)?;
        let context = &self.run.context;
        let (tables, files) = (context.tables().ok_or_else(no_tables)?, context.files().ok_or_else(no_files)?);
        let name = tables.name(table).unwrap_or_default();
        let rows = tables.rows_of(table)?;
        let text = files.form()?.text(table, rows, context.texts()).map_err(|why| Refusal::new(format!("table \"{name}\" isn't written into {file}: {why}")))?;
        let told = format!("{file} isn't written: table \"{name}\" never writes files");
        self.looked += text.len() as u64;
        let time = self.run.time;
        let tell = self.run.context.files_mut().ok_or_else(no_files)?.write(time, table, file, text, writes)?;
        Ok(tell.then_some(told))
    }

    /// The file a table reads or writes, and where a write of it goes.
    fn csv_of(&self, table: TableId, file: Option<&str>) -> Result<(Arc<str>, crate::files::CsvWrites), TableError> {
        let context = &self.run.context;
        let tables = context.tables().ok_or_else(no_tables)?;
        let csv = tables.csv(table)?;
        let Some(name) = file.or(csv.file.as_deref()) else {
            return Err(Refusal::new(format!("table \"{}\" remembers no CSV file: name one, such as \"orders.csv\"", tables.name(table).unwrap_or_default())).into());
        };
        Ok((context.files().ok_or_else(no_files)?.place(name)?, csv.writes))
    }

    /// The first row of a table that matches, from this one on (ADR 0047). What a search looks at
    /// isn't noted for the decision record, which a long table would fill.
    pub fn find_row(&mut self, table: TableId, from: u32, condition: &[Term<'_>]) -> Result<Option<u32>, TableError> {
        self.search(table, condition, |search| search.first(from))
    }

    /// Every row that matches, in order.
    pub fn find_rows(&mut self, table: TableId, condition: &[Term<'_>]) -> Result<Vec<u32>, TableError> {
        self.search(table, condition, |search| search.all())
    }

    pub fn count_rows(&mut self, table: TableId, condition: &[Term<'_>]) -> Result<u32, TableError> {
        self.search(table, condition, |search| search.count())
    }

    fn search<R>(&mut self, table: TableId, condition: &[Term<'_>], find: impl FnOnce(&mut crate::search::Search<'_>) -> R) -> Result<R, TableError> {
        let context = &self.run.context;
        let mut search = context.tables().ok_or_else(no_tables)?.search(table, condition, context.texts())?;
        let found = find(&mut search);
        self.looked += search.looked();
        Ok(found)
    }

    /// A figure of a table's column, empty cells left out, `None` where all are.
    pub fn column_figure(&mut self, table: TableId, column: ColumnBy<'_>, figure: ColumnFigure) -> Result<Option<f64>, TableError> {
        self.look_at_all(table, 1);
        self.tables().ok_or_else(no_tables)?.figure(table, column, figure)
    }

    /// The row of the order a Source is at in its order list, one past the last once it is past them
    /// all: every row before it is done. `None` if it works off no order list.
    pub fn current_order(&self, source: u32) -> Option<u32> {
        self.tables()?.current_order(source)
    }

    /// How many cells the functions that go through a table's rows have looked at or moved, and how
    /// many bytes of a CSV file they have read or written, since this was last asked, for the code's host to charge the code for.
    pub fn take_looked(&mut self) -> u64 {
        std::mem::take(&mut self.looked)
    }

    fn look_at_all(&mut self, table: TableId, times: u64) {
        self.looked += self.table(table).map_or(0, |rows| u64::from(rows.rows())) * times;
    }

    /// A change that may give a table more rows than it may have, which ends the run once this call
    /// returns.
    fn add_to_table(&mut self, table: TableId, add: impl FnOnce(&mut crate::tables::Tables, Option<&crate::attributes::Texts>) -> Result<(), Unwritten>) -> Result<(), TableError> {
        let mut full = false;
        let done = self.change_table(|tables, texts| {
            add(tables, texts).or_else(|why| match why {
                Unwritten::Refused(why) => Err(why),
                Unwritten::Full => {
                    full = true;
                    Ok(())
                }
            })
        });
        if !full {
            return done;
        }
        let error = self.run.context.tables().expect("it has the table").full(table, self.run.time);
        let refused = Refusal::new(error.to_string()).into();
        self.run.context.fail(error);
        Err(refused)
    }

    fn change_table(&mut self, change: impl FnOnce(&mut crate::tables::Tables, Option<&crate::attributes::Texts>) -> Result<(), TableError>) -> Result<(), TableError> {
        self.allow(false)?;
        let (tables, texts) = self.run.context.tables_mut().ok_or_else(no_tables)?;
        change(tables, texts.map(|texts| &*texts))?;
        self.run.wake_sources();
        Ok(())
    }

    /// The MUs on the carrier `mu`, in place order, each with its place (ADR 0036).
    pub fn load_of(&self, mu: u32) -> Vec<(u32, u32)> {
        self.run.context.loads().map_or_else(Vec::new, |loads| loads.load_of(mu).iter().map(|carried| (carried.place, carried.mu.id)).collect())
    }

    pub fn set_mu_value(&mut self, mu: u32, attribute: crate::attributes::AttributeId, value: f64) -> Result<(), Refusal> {
        let done = self.set_mu_value_unnoted(mu, attribute, value);
        self.note_action(crate::hooks::Action::SetValue { mu, attribute, value }, &done);
        done
    }

    pub fn load_onto(&mut self, mu: u32, carrier: u32, place: Option<u32>) -> Result<(), Refusal> {
        let done = self.load_onto_unnoted(mu, carrier, place);
        self.note_action(crate::hooks::Action::LoadOnto { mu, carrier, place }, &done);
        done
    }

    pub fn unload_to(&mut self, mu: u32, to: u32) -> Result<(), Refusal> {
        let done = self.unload_to_unnoted(mu, to);
        self.note_action(crate::hooks::Action::UnloadTo { mu, to }, &done);
        done
    }

    /// Sets the MU's value of an attribute its class has.
    fn set_mu_value_unnoted(&mut self, mu: u32, attribute: crate::attributes::AttributeId, value: f64) -> Result<(), Refusal> {
        self.allow(false)?;
        self.holder(mu)?;
        let values = self.run.context.values_mut().ok_or_else(|| Refusal::new("the model's MU classes have no attributes"))?;
        let before = values.get(mu, attribute);
        if !values.set(mu, attribute, value) {
            return Err(Refusal::new(format!("MU {mu}'s class has no attribute {attribute}")));
        }
        if let Some(before) = before {
            self.observe_value(mu, attribute, before, value);
        }
        Ok(())
    }

    fn set_object_value_unnoted(&mut self, object: u32, attribute: AttributeId, value: f64) -> Result<(), Refusal> {
        self.allow(false)?;
        self.exists(object)?;
        if self.object_value(object, attribute).is_none() {
            return Err(Refusal::new(format!("object {object} has no attribute {attribute} of its own")));
        }
        if !value.is_finite() {
            return Err(Refusal::new(format!("{value} is no value an attribute can have")));
        }
        if let Some(call) = self.run.change_object_value(object, attribute, value) {
            self.note_in_order(call);
        }
        Ok(())
    }

    /// Notes a call an attribute's change makes, which runs after this one: among those of the
    /// objects code changes, in the order it changes them, when objects are observed.
    fn note_in_order(&mut self, call: HookCall) {
        let count = self.run.context.occurrence_count();
        match self.run.observing.as_mut() {
            Some(observing) => observing.called_by_code(count, call),
            None => self.run.context.note(call),
        }
    }

    /// Notes the calls the MU's class's observer makes for its value changing (ADR 0038), which
    /// run after this call.
    fn observe_value(&mut self, mu: u32, attribute: crate::attributes::AttributeId, before: f64, after: f64) {
        if !self.run.observed {
            return;
        }
        let Some(table) = self.run.hook_table.clone() else { return };
        if !table.observes_mus() {
            return;
        }
        let Some((object, unit)) = self.mu_copy(mu) else {
            debug_assert!(false, "MU {mu} set a value but its holder doesn't hold it");
            return;
        };
        let Some(observer) = table.mu_kind_observer(unit.kind()) else { return };
        let Some(call) = crate::observers::mu_value_changed(observer, object, &unit, attribute, before, after) else { return };
        self.note_in_order(call);
    }

    /// The object holding the MU, or carrying it at any depth, and a copy of it.
    fn mu_copy(&self, mu: u32) -> Option<(u32, crate::flows::MoveableUnit)> {
        let object = self.location(mu)?;
        if let Some(loads) = self.run.context.loads() {
            if let Some(carrier) = loads.carrier_of(mu) {
                return loads.find(carrier, mu).map(|carried| (object, carried.mu.clone()));
            }
        }
        let held = &self.run.objects[object as usize];
        (0..held.glance().held).filter_map(|index| held.held_mu(index)).find(|unit| unit.id == mu).map(|unit| (object, unit.clone()))
    }

    /// Takes the MU out of the object holding it, whatever it is doing, and loads it onto the
    /// carrier `carrier`, which an object holds, at `place` or its first free place (ADR 0036).
    fn load_onto_unnoted(&mut self, mu: u32, carrier: u32, place: Option<u32>) -> Result<(), Refusal> {
        self.allow(true)?;
        if mu == carrier {
            return Err(Refusal::new(format!("MU {mu} can't carry itself")));
        }
        let from = self.holder(mu)?;
        let run = &mut *self.run;
        let now = run.time;
        let Some(loads) = run.context.loads() else {
            return Err(Refusal::new("no MU class of the model has a capacity, so nothing can carry"));
        };
        if loads.carrier_of(mu).is_some() {
            return Err(Refusal::new(format!("MU {mu} is on a carrier: unload it first")));
        }
        if loads.carrier_of(carrier).is_some() {
            return Err(Refusal::new(format!("MU {carrier} is itself carried: load onto an MU an object holds")));
        }
        let Some(at) = run.location_of(carrier) else {
            return Err(Refusal::new(format!("MU {carrier} isn't in the run")));
        };
        let held = run.objects[at as usize].report(now);
        let Some(kind) = held.contents.iter().position(|&held| held == carrier).and_then(|at| held.content_kinds.get(at).copied()) else {
            return Err(Refusal::new(format!("object {at} doesn't hold MU {carrier}")));
        };
        let carrier_mu = crate::flows::MoveableUnit::new(carrier, SimTime::ZERO, kind);
        let Some(loads) = run.context.loads() else { unreachable!("checked above") };
        let free = loads.free_places(&carrier_mu);
        match place {
            Some(place) if place >= loads.capacity(kind) || loads.load_of(carrier).iter().any(|carried| carried.place == place) => {
                return Err(Refusal::new(format!("MU {carrier} has no free place {place}")));
            }
            None if free == 0 => return Err(Refusal::new(format!("MU {carrier} has no free place"))),
            _ => {}
        }
        let (before, from_object) = run.objects.split_at_mut(from as usize);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let taken = object[0].take_out(mu, &mut run.context, &mut others)?;
        if let Some(Distributing::Code(coded)) = object[0].distribution_mut() {
            coded.forget_mu(mu);
        }
        // It goes to the carrier's object first, as a view sees it, then onto the carrier.
        if from != at {
            run.context.record(crate::report::OccurrenceKind::MuMoved { mu_id: mu, from, to: at });
        }
        run.context.load(&carrier_mu, taken, place, at).map_err(|_| Refusal::new(format!("MU {carrier} has no room for MU {mu}")))?;
        run.queue_scheduled();
        Ok(())
    }

    /// Takes the carried MU off its carrier into an object that takes it now, connected or not
    /// (ADR 0036), with what it carries in turn.
    fn unload_to_unnoted(&mut self, mu: u32, to: u32) -> Result<(), Refusal> {
        self.allow(true)?;
        self.exists(to)?;
        let run = &mut *self.run;
        if run.context.loads().and_then(|loads| loads.carrier_of(mu)).is_none() {
            return Err(Refusal::new(format!("MU {mu} isn't on a carrier")));
        }
        let target = &run.objects[to as usize];
        if target.reads_mu_kind() {
            return Err(Refusal::new(format!("object {to} is a conveyor: unload onto a Station, Buffer or Drain, then move it")));
        }
        if !target.is_entrance_allowed() {
            return Err(Refusal::new(format!("object {to} doesn't take an MU now")));
        }
        let unloaded = run.context.unload(mu, to).expect("checked it is carried");
        // It enters as any MU does: with the time the Station's lines or code give it.
        run.context.unloaded_into(to, &unloaded);
        let entered = crate::materialflow_objects::model_object::enter_unloaded(&mut run.objects, to, unloaded, &mut run.context).expect("an object that takes an MU now takes it");
        if let Some(entered) = entered {
            run.context.schedule(entered);
        }
        run.queue_scheduled();
        Ok(())
    }

    fn allow(&self, needs_running: bool) -> Result<(), Refusal> {
        match self.access {
            Access::ReadOnly => Err(Refusal::new("the hook before Reset may only read and log")),
            Access::NotStarted if needs_running => Err(Refusal::new("objects haven't started yet: do this from the hook after Init on")),
            _ => Ok(()),
        }
    }

    fn exists(&self, id: u32) -> Result<(), Refusal> {
        if id < self.object_count() { Ok(()) } else { Err(Refusal::new(format!("object {id} is not in the model"))) }
    }

    /// The object holding the MU, if it is in the run.
    pub fn location(&self, mu: u32) -> Option<u32> {
        self.run.location_of(mu)
    }

    /// The object holding the MU, or why there is none.
    fn holder(&self, mu: u32) -> Result<u32, Refusal> {
        self.location(mu).ok_or_else(|| Refusal::new(format!("MU {mu} isn't in the run")))
    }

    /// Moves the MU from the object holding it into another that takes it now, connected or not,
    /// whatever the MU is doing: work on it stops. Its old object's hook on exit and its new
    /// object's hook on entry run after this call.
    fn move_mu_unnoted(&mut self, mu: u32, to: u32) -> Result<(), Refusal> {
        self.allow(true)?;
        let from = self.holder(mu)?;
        self.exists(to)?;
        if from == to {
            return Err(Refusal::new(format!("MU {mu} would move from object {from} into itself")));
        }
        let run = &mut *self.run;
        let now = run.time;
        let target = &run.objects[to as usize];
        let onto_belt = target.reads_mu_kind();
        if onto_belt {
            // It goes on as from an object without geometry: lengthwise, its booking point at the start.
            let held = run.objects[from as usize].report(now);
            let Some(kind) = held.contents.iter().position(|&held| held == mu).and_then(|at| held.content_kinds.get(at).copied()) else {
                return Err(Refusal::new(format!("object {from} doesn't hold MU {mu}")));
            };
            if target.as_conveyor().and_then(Conveyor::cross).is_some_and(|cross| cross.entry_side(from).is_none()) {
                return Err(Refusal::new(format!("object {to} is a cross conveyor, which takes an MU only from one of its predecessors, at the side it comes in by")));
            }
            if !target.accepts_with(&Offer { kind, mu, from, from_belt: false, crosswise: false }, now, &run.context) {
                return Err(Refusal::new(format!("object {to} doesn't take MU {mu} now")));
            }
        } else if !target.is_entrance_allowed() {
            return Err(Refusal::new(format!("object {to} doesn't take an MU now")));
        }
        let (before, from_object) = run.objects.split_at_mut(from as usize);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let taken = object[0].take_out(mu, &mut run.context, &mut others)?;
        if let Some(Distributing::Code(coded)) = object[0].distribution_mut() {
            coded.forget_mu(mu);
        }
        run.context.moved_by_code(&taken, from, to);
        if onto_belt {
            others.get_mut(to).arriving(from, false);
        }
        let entered = if run.context.decides_times() {
            let giver = crate::rules::Peer { id: from, keeper: object[0].statistics_keeper(), kind: object[0].kind() };
            crate::materialflow_objects::model_object::enter_deciding_time(&mut others, to, giver, taken, false, &mut run.context)
        } else {
            others.get_mut(to).enter(taken, &mut run.context)
        };
        let entered = entered.expect("an object that takes an MU now takes it");
        if let Some(entered) = entered {
            run.context.schedule(entered);
        }
        run.queue_scheduled();
        Ok(())
    }

    /// Moves the MU from the object holding it onto a conveyor, connected or not, with its `point`
    /// (front, booking point or rear) `at` metres from the conveyor's start, whole at once, where
    /// there is room for it: its front at most at the end, its booking point at or past the start,
    /// and within the gap of no other MU. `move_mu` puts it on as an object without geometry would,
    /// its booking point at the start. Its hooks run as for `move_mu`, the conveyor's on entry at
    /// the rear once its rear is on if it hangs behind the start.
    fn place_mu_unnoted(&mut self, mu: u32, to: u32, at: f64, point: crate::hooks::TriggerPoint) -> Result<(), Refusal> {
        self.allow(true)?;
        let from = self.holder(mu)?;
        self.exists(to)?;
        if from == to {
            return Err(Refusal::new(format!("MU {mu} would move from object {from} into itself")));
        }
        let run = &mut *self.run;
        let now = run.time;
        let held = run.objects[from as usize].report(now);
        let Some(kind) = held.contents.iter().position(|&held| held == mu).and_then(|at| held.content_kinds.get(at).copied()) else {
            return Err(Refusal::new(format!("object {from} doesn't hold MU {mu}")));
        };
        let front = {
            let (before, to_object) = run.objects.split_at_mut(to as usize);
            let (object, after) = to_object.split_at_mut(1);
            let Some(conveyor) = object[0].as_conveyor() else {
                return Err(Refusal::new(format!("object {to} isn't a conveyor, so an MU has no place on it")));
            };
            conveyor.place_for(kind, at, point, &OtherObjects::new(before, after), now)?
        };
        let (before, from_object) = run.objects.split_at_mut(from as usize);
        let (object, after) = from_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        let taken = object[0].take_out(mu, &mut run.context, &mut others)?;
        if let Some(Distributing::Code(coded)) = object[0].distribution_mut() {
            coded.forget_mu(mu);
        }
        run.context.moved_by_code(&taken, from, to);
        run.queue_scheduled();
        let index = to as usize;
        let (before, to_object) = run.objects.split_at_mut(index);
        let (object, after) = to_object.split_at_mut(1);
        let mut others = OtherObjects::new(before, after);
        object[0].as_conveyor_mut().expect("checked above").place(taken, front, &mut run.context, &mut others);
        run.queue_scheduled();
        Ok(())
    }

    /// Changes a Station's process time from its next MU on, as an intervention does.
    fn set_process_time_unnoted(&mut self, object: u32, process_time: SimTime) -> Result<(), Refusal> {
        self.allow(false)?;
        self.run.change_process_time(object, process_time).map_err(|error| Refusal::new(error.to_string()))?;
        let count = self.run.context.occurrence_count();
        if let Some(observing) = self.run.observing.as_mut() {
            observing.process_time_set_by_code(count, object);
        }
        Ok(())
    }

    /// Gives the MU in work at a Station this much work from now: from a hook on entry, its own
    /// process time.
    fn set_work_time_unnoted(&mut self, object: u32, mu: u32, work: SimTime) -> Result<(), Refusal> {
        self.allow(true)?;
        self.exists(object)?;
        let run = &mut *self.run;
        run.objects[object as usize].set_work_time(mu, work, &mut run.context)?;
        run.queue_scheduled();
        Ok(())
    }

    /// Pauses the object, or ends that.
    fn pause_unnoted(&mut self, object: u32, on: bool) -> Result<(), Refusal> {
        self.interrupt(object, if on { EventType::PauseOn } else { EventType::PauseOff })
    }

    /// Stops the object by hand, or ends that.
    fn stop_unnoted(&mut self, object: u32, on: bool) -> Result<(), Refusal> {
        self.interrupt(object, if on { EventType::StopOn } else { EventType::StopOff })
    }

    fn interrupt(&mut self, object: u32, eventtype: EventType) -> Result<(), Refusal> {
        self.allow(true)?;
        self.exists(object)?;
        self.run.execute_now(object, eventtype).map_err(|error| Refusal::new(error.to_string()))
    }

    /// Calls `function` again `after` from now, with `data`.
    fn call_at_unnoted(&mut self, after: SimTime, function: HookFunction, data: u32) -> Result<(), Refusal> {
        self.allow(false)?;
        let at = self.run.time + after;
        self.run.push_event(at, EventType::Timer { function, data }, NO_OBJECT);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materialflow_objects::records_then_fails::RecordsThenFails;

    fn secs(s: u64) -> SimTime {
        SimTime::from_secs(s)
    }

    fn fails_at_five_seconds() -> SimulationRun {
        let mut run = SimulationRun::new(vec![ModelObject::RecordsThenFails(RecordsThenFails::new(secs(5)))], 0, vec![0], vec![DistributionRule::RoundRobin], Arc::default());
        run.set_recording(Recording::ALL);
        run
    }

    #[test]
    fn an_error_from_a_step_carries_what_the_event_recorded_before_it_failed() {
        let mut run = fails_at_five_seconds();
        run.init().unwrap();
        let failure = run.step().unwrap_err();
        assert_eq!(failure.error, RunError::ObjectFailed { object_id: 0, time: secs(5) });
        assert_eq!(failure.occurrences, vec![Occurrence { time: secs(5), kind: OccurrenceKind::Blocked { object_id: 0 } }]);
    }

    #[test]
    fn occurrences_carried_by_an_error_are_not_reported_again() {
        let mut run = fails_at_five_seconds();
        run.init().unwrap();
        run.step().unwrap_err();
        run.schedule_event(secs(6), EventType::StartFailure(0), 0).unwrap();
        let failure = run.step().unwrap_err();
        assert_eq!(failure.occurrences, vec![Occurrence { time: secs(6), kind: OccurrenceKind::Blocked { object_id: 0 } }]);
    }
}
