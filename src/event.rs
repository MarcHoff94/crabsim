
use std::cmp::Ordering;

use crate::report::{Occurrence, OccurrenceKind, Recording};
use crate::time::SimTime;

/// Names the MU an `MUExit` is for and how many times its object had been stopped
/// when that exit was scheduled. The event heap can't cancel events, so an exit
/// scheduled before a stop stays queued and is recognised as stale by this count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExitTicket {
    pub mu_id: u32,
    pub stop_count: u32,
}

impl ExitTicket {
    pub fn new(mu_id: u32) -> ExitTicket {
        ExitTicket { mu_id, stop_count: 0 }
    }
}

/// What a material-flow object gets while handling an event: the current simulation
/// time, a place to record occurrences, new MU identities, and the model's work plans and
/// destinations.
#[derive(Clone)]
pub struct EventContext {
    pub time: SimTime,
    pub seq: u64,
    /// The model's work plans and destinations (spec issue 148), which never change during a run.
    /// Shared, since a checkpoint clones the context and the table can be large.
    pub routing: std::sync::Arc<crate::routing::Routing>,
    next_mu_id: u32,
    recording: Recording,
    occurrences: Vec<Occurrence>,
    /// The events the object in hand schedules, in order. The run moves them into its queue
    /// after each event and keeps the memory, so scheduling allocates nothing once it has grown.
    scheduled: Vec<EventTemplate>,
    /// Which objects have which hooks (ADR 0029), or `None` in a model without user code, which
    /// then pays one check at each entry and exit.
    hooks: Option<std::sync::Arc<crate::hooks::HookTable>>,
    /// The calls of user code noted since the run last made them, first noted first. The run
    /// makes them right after the event that noted them.
    calls: std::collections::VecDeque<crate::hooks::HookCall>,
    /// The calls at the rear of the MU that moved last, until the conveyor that tracks its rear
    /// takes them (`take_rears`).
    rears: std::collections::VecDeque<crate::hooks::HookCall>,
    /// Whether anything watches MUs move or come into being: recording, user code or a watch. One
    /// check at each move and creation, the same a run recording nothing always paid.
    watching: bool,
    /// Whether anything but recording watches MUs move: user code or a watch. One check at each
    /// move a run records, the same recording with user code always paid.
    beyond_recording: bool,
    /// Where each MU in the run is, written at every move.
    locations: crate::locations::MuLocations,
    /// The watches and Stations' time rules (ADR 0030), behind one pointer, or `None` in a run with
    /// neither: the context is read at every event, and on a model of thousands of objects a
    /// context 16 bytes larger cost several percent.
    expectations: Option<Box<Extras>>,
}

/// What only runs judging expectations, with Stations' time rules or keeping the decision record
/// carry in their context.
#[derive(Clone, Default)]
struct Extras {
    /// Which MUs the watched objects take, and what each watch has seen.
    watches: Option<crate::watch::Watching>,
    /// Every Station's time rules.
    times: Option<crate::rules::TimeTable>,
    /// The decisions recorded since they were last taken, in the order of their `Decided`
    /// occurrences (ADR 0030).
    decisions: Vec<crate::decisions::RecordedDecision>,
    /// User code's log lines since they were last taken.
    logs: Vec<crate::hooks::LoggedLine>,
    /// Where the run stops when user code is called.
    breakpoints: Vec<crate::hooks::Breakpoint>,
    /// How many matching calls each breakpoint has seen.
    break_counts: Vec<u64>,
    /// The run stops before the call rather than after its event's calls (spec issue 156, PR 3c).
    break_before: bool,
    /// The call the run stopped before is made without stopping again when it goes on.
    resuming: bool,
    /// The run stops before the next call, whatever it is: a debugger's step.
    stop_next: bool,
    /// What each carrier carries (ADR 0036), in a run whose model can carry.
    loads: Option<crate::loads::Loads>,
    /// Every MU's attributes (ADR 0036), in a run whose model declares any.
    values: Option<crate::attributes::MuValues>,
    /// Every object's own attributes (ADR 0044), in a run whose model declares any.
    objects: Option<crate::attributes::ObjectValues>,
    /// The texts attributes' values are the places of, in a run whose model has any.
    texts: Option<crate::attributes::Texts>,
    /// The tables' rows (ADR 0044), in a run whose model has any.
    tables: Option<crate::tables::Tables>,
    /// The CSV files code read and wrote (ADR 0047), in a run given any: rarely looked at, so behind
    /// a pointer of their own.
    files: Option<Box<crate::files::RunFiles>>,
    /// How many MUs of each class are in the run (ADR 0036), in a run asked to count them.
    classes: Option<crate::mu_classes::ClassCounts>,
    /// Why the object handling the event failed, when it can say more than that it failed: the run
    /// reports this rather than `RunError::ObjectFailed`.
    failure: Option<crate::error::RunError>,
}

impl Extras {
    #[inline]
    fn facts(&self) -> crate::rules::MuFacts<'_> {
        crate::rules::MuFacts { values: self.values.as_ref(), loads: self.loads.as_ref(), objects: self.objects.as_ref(), tables: self.tables.as_ref(), texts: self.texts.as_ref() }
    }
}

impl EventContext {
    pub fn new(first_mu_id: u32, recording: Recording) -> EventContext {
        EventContext {
            time: SimTime::ZERO,
            seq: 0,
            routing: Default::default(),
            next_mu_id: first_mu_id,
            recording,
            occurrences: Vec::new(),
            scheduled: Vec::new(),
            hooks: None,
            calls: std::collections::VecDeque::new(),
            rears: std::collections::VecDeque::new(),
            watching: recording != Recording::NOTHING,
            beyond_recording: false,
            locations: crate::locations::MuLocations::new(first_mu_id),
            expectations: None,
        }
    }

    /// The same, noting calls of user code by this table of hooks.
    pub fn with_hooks(mut self, hooks: Option<std::sync::Arc<crate::hooks::HookTable>>) -> EventContext {
        self.hooks = hooks;
        self.watching = self.is_watching();
        self
    }

    /// The same, checking the MUs entering the watched objects (ADR 0030), having seen none yet.
    pub(crate) fn with_watches(mut self, watches: Option<&crate::watch::Watching>) -> EventContext {
        self.extras().watches = watches.map(crate::watch::Watching::fresh);
        self.tidy_extras();
        self.watching = self.is_watching();
        self
    }

    /// What only some runs carry, made when first needed.
    fn extras(&mut self) -> &mut Extras {
        self.expectations.get_or_insert_with(Box::default)
    }

    /// Drops the extras if they hold nothing, so a run without them checks one pointer.
    fn tidy_extras(&mut self) {
        if self.expectations.as_ref().is_some_and(|extras| {
            extras.watches.is_none()
                && extras.times.is_none()
                && extras.decisions.is_empty()
                && extras.logs.is_empty()
                && extras.breakpoints.is_empty()
                && !extras.break_before
                && !extras.resuming
                && !extras.stop_next
                && extras.loads.is_none()
                && extras.values.is_none()
                && extras.objects.is_none()
                && extras.texts.is_none()
                && extras.tables.is_none()
                && extras.files.is_none()
                && extras.classes.is_none()
                && extras.failure.is_none()
        }) {
            self.expectations = None;
        }
    }

    fn watches(&self) -> Option<&crate::watch::Watching> {
        self.expectations.as_ref().and_then(|extras| extras.watches.as_ref())
    }

    fn watches_mut(&mut self) -> Option<&mut crate::watch::Watching> {
        self.expectations.as_mut().and_then(|extras| extras.watches.as_mut())
    }

    /// The same, with these Stations' time rules, their stretches having kept nothing.
    pub(crate) fn with_times(mut self, times: Option<&crate::rules::TimeTable>) -> EventContext {
        self.extras().times = times.map(crate::rules::TimeTable::fresh);
        self.tidy_extras();
        self
    }

    /// The same, carrying nothing yet, with the carriers' capacities `loads` has, in a model that
    /// can carry (ADR 0036). A model that can carry enters every MU as one with time rules does
    /// (`decides_times`), which comes to the same.
    pub(crate) fn with_loads(mut self, loads: Option<&crate::loads::Loads>) -> EventContext {
        self.extras().loads = loads.map(crate::loads::Loads::fresh);
        self.tidy_extras();
        self
    }

    /// The same, no MU having values yet, with the attributes `values` declares, in a model that
    /// declares any (ADR 0036).
    pub(crate) fn with_values(mut self, values: Option<&crate::attributes::MuValues>) -> EventContext {
        self.extras().values = values.map(crate::attributes::MuValues::fresh);
        self.tidy_extras();
        self
    }

    /// The same, objects' own attributes and the texts being these (ADR 0044).
    pub(crate) fn with_object_values(mut self, objects: Option<crate::attributes::ObjectValues>, texts: Option<crate::attributes::Texts>) -> EventContext {
        let extras = self.extras();
        extras.objects = objects;
        extras.texts = texts;
        self.tidy_extras();
        self
    }

    /// The same, with these tables (ADR 0044).
    pub(crate) fn with_tables(mut self, tables: Option<crate::tables::Tables>) -> EventContext {
        self.extras().tables = tables;
        self.tidy_extras();
        self
    }

    /// The same, with these files for code (ADR 0047).
    pub(crate) fn with_files(mut self, files: Option<Box<crate::files::RunFiles>>) -> EventContext {
        self.extras().files = files;
        self.tidy_extras();
        self
    }

    pub(crate) fn files(&self) -> Option<&crate::files::RunFiles> {
        self.expectations.as_ref().and_then(|extras| extras.files.as_deref())
    }

    pub(crate) fn files_mut(&mut self) -> Option<&mut crate::files::RunFiles> {
        self.expectations.as_mut().and_then(|extras| extras.files.as_deref_mut())
    }

    /// The tables, in a run whose model has any (ADR 0044).
    pub fn tables(&self) -> Option<&crate::tables::Tables> {
        self.expectations.as_ref().and_then(|extras| extras.tables.as_ref())
    }

    /// The tables, and the texts their cells may be the places of.
    pub(crate) fn tables_mut(&mut self) -> Option<(&mut crate::tables::Tables, Option<&mut crate::attributes::Texts>)> {
        let extras = self.expectations.as_deref_mut()?;
        Some((extras.tables.as_mut()?, extras.texts.as_mut()))
    }

    /// What a Source working off an order list, without an MU, does now (ADR 0044).
    pub(crate) fn next_order(&mut self, source: u32) -> crate::orders::Next {
        let now = self.time;
        self.tables_mut().map_or(crate::orders::Next::Wait, |(tables, _)| tables.next_order(source, now))
    }

    /// Gives the MU a Source just made the attributes its order has for it, where its class has them.
    pub(crate) fn give_order_values(&mut self, mu: u32, source: u32) {
        let Some(Extras { tables: Some(tables), values: Some(values), .. }) = self.expectations.as_deref_mut() else { return };
        for (attribute, value) in tables.order_values(source) {
            values.set(mu, attribute, value);
        }
    }

    /// The event for a Source to look at its order list has come: whether it still waits for one.
    pub(crate) fn looks_for_order(&mut self, source: u32) -> bool {
        let now = self.time;
        self.tables_mut().is_some_and(|(tables, _)| tables.orders().looks(source, now))
    }

    /// Whether a Source has no MU because there was no order for one.
    pub(crate) fn waits_for_order(&mut self, source: u32) -> bool {
        self.tables_mut().is_some_and(|(tables, _)| tables.orders().waits(source))
    }

    /// Every object's own attributes, in a run whose model declares any (ADR 0044).
    pub fn object_values(&self) -> Option<&crate::attributes::ObjectValues> {
        self.expectations.as_ref().and_then(|extras| extras.objects.as_ref())
    }

    pub(crate) fn object_values_mut(&mut self) -> Option<&mut crate::attributes::ObjectValues> {
        self.expectations.as_mut().and_then(|extras| extras.objects.as_mut())
    }

    /// The texts attributes' values are the places of.
    pub(crate) fn texts(&self) -> Option<&crate::attributes::Texts> {
        self.expectations.as_ref().and_then(|extras| extras.texts.as_ref())
    }

    pub(crate) fn texts_mut(&mut self) -> Option<&mut crate::attributes::Texts> {
        self.expectations.as_mut().and_then(|extras| extras.texts.as_mut())
    }

    /// The same, counting the MUs of these classes from nothing (ADR 0036).
    pub(crate) fn with_classes(mut self, classes: Option<&crate::mu_classes::ClassCounts>) -> EventContext {
        self.extras().classes = classes.map(crate::mu_classes::ClassCounts::fresh);
        self.tidy_extras();
        self
    }

    /// How many MUs of each class are in the run, in a run counting them.
    pub(crate) fn classes(&self) -> Option<&crate::mu_classes::ClassCounts> {
        self.expectations.as_ref().and_then(|extras| extras.classes.as_ref())
    }

    /// The counts, and the loads to tell carriers by, together.
    fn classes_and_loads(&mut self) -> Option<(&mut crate::mu_classes::ClassCounts, Option<&crate::loads::Loads>)> {
        let extras = self.expectations.as_deref_mut()?;
        Some((extras.classes.as_mut()?, extras.loads.as_ref()))
    }

    /// The MU is in the run, carrying nothing: a Source made it, or it starts there.
    fn count_made(&mut self, mu: &crate::flows::MoveableUnit) {
        let time = self.time;
        if let Some((classes, loads)) = self.classes_and_loads() {
            let carrier = loads.is_some_and(|loads| loads.capacity(mu.kind()) > 0);
            classes.made(mu.kind(), carrier, time);
        }
    }

    /// Forgets the counts' averages and maxima, as statistics start afresh at `time`: the run's
    /// clock, which may be past the last event, whose time the context has.
    pub(crate) fn clear_classes(&mut self, time: SimTime) {
        if let Some(classes) = self.expectations.as_mut().and_then(|extras| extras.classes.as_mut()) {
            classes.clear(time);
        }
    }

    /// What a rule reads beyond the MU and the objects: the MU's attributes and load (ADR 0036),
    /// objects' own attributes and tables (ADR 0044).
    #[inline]
    pub(crate) fn mu_facts(&self) -> crate::rules::MuFacts<'_> {
        self.expectations.as_deref().map_or_else(Default::default, Extras::facts)
    }

    /// Every MU's attributes, in a run whose model declares any.
    pub fn values(&self) -> Option<&crate::attributes::MuValues> {
        self.expectations.as_ref().and_then(|extras| extras.values.as_ref())
    }

    pub(crate) fn values_mut(&mut self) -> Option<&mut crate::attributes::MuValues> {
        self.expectations.as_mut().and_then(|extras| extras.values.as_mut())
    }

    /// The MU's value of `attribute`, if the run has values and its class the attribute.
    pub fn mu_value(&self, mu: u32, attribute: crate::attributes::AttributeId) -> Option<f64> {
        self.values()?.get(mu, attribute)
    }

    /// A Source made `mu`: it gets its class's attributes, if the run has any (ADR 0036). Called
    /// behind the one check of `decides_times`, so a run without extras pays nothing more.
    #[cold]
    #[inline(never)]
    pub(crate) fn made_with_extras(&mut self, mu: &crate::flows::MoveableUnit, source: u32) {
        if let Some(values) = self.values_mut() {
            values.made(mu.id, mu.kind(), source);
        }
        self.count_made(mu);
    }

    /// The MU left the run into a Drain, with everything it carries and every value (ADR 0036).
    /// Called behind the one check of `decides_times`.
    #[cold]
    #[inline(never)]
    pub(crate) fn left_with_extras(&mut self, mu: &crate::flows::MoveableUnit) {
        let time = self.time;
        if let Some((classes, loads)) = self.classes_and_loads() {
            let carrier = loads.is_some_and(|loads| loads.capacity(mu.kind()) > 0);
            let empty = !loads.is_some_and(|loads| loads.carries(mu.id));
            classes.gone(mu.kind(), carrier, empty, time);
        }
        if self.carries() {
            self.delete_load(mu.id);
        }
        if let Some(values) = self.values_mut() {
            values.gone(mu.id);
        }
    }

    /// What each carrier carries, in a run whose model can carry.
    pub fn loads(&self) -> Option<&crate::loads::Loads> {
        self.expectations
            .as_ref()
            .and_then(|extras| extras.loads.as_ref())
    }

    fn loads_mut(&mut self) -> Option<&mut crate::loads::Loads> {
        self.expectations
            .as_mut()
            .and_then(|extras| extras.loads.as_mut())
    }

    /// Whether the run's model can carry: one check, made only where an MU may carry something.
    #[inline]
    pub(crate) fn carries(&self) -> bool {
        self.expectations
            .as_ref()
            .is_some_and(|extras| extras.loads.is_some())
    }

    /// Puts `mu` on `carrier` at the object `at`, at `place` or the carrier's first free place, and
    /// records it (ADR 0036). Gives the MU back if the carrier has no room there, or the model
    /// can't carry.
    pub(crate) fn load(
        &mut self,
        carrier: &crate::flows::MoveableUnit,
        mu: crate::flows::MoveableUnit,
        place: Option<u32>,
        at: u32,
    ) -> Result<u32, crate::flows::MoveableUnit> {
        let (mu_id, kind) = (mu.id, mu.kind());
        let Some(loads) = self.loads_mut() else {
            return Err(mu);
        };
        let was_empty = !loads.carries(carrier.id);
        let place = loads.load(carrier, mu, place)?;
        if was_empty {
            let time = self.time;
            if let Some((classes, _)) = self.classes_and_loads() {
                classes.load_changed(carrier.kind(), false, time);
            }
        }
        self.locations.set(mu_id, crate::locations::CARRIED);
        self.record(OccurrenceKind::Loaded {
            carrier: carrier.id,
            mu: mu_id,
            place,
            kind,
            at,
        });
        Ok(place)
    }

    /// Takes the MU off its carrier at the object `at`, which holds it now, and records it (ADR
    /// 0036). Gives the MU, its own load still on it, or `None` if it isn't carried.
    pub(crate) fn unload(&mut self, mu: u32, at: u32) -> Option<crate::flows::MoveableUnit> {
        let loads = self.loads_mut()?;
        let carrier_kind = loads.carrier_kind(mu)?;
        let (carrier, unloaded) = loads.unload(mu)?;
        let emptied = !loads.carries(carrier);
        if emptied {
            let time = self.time;
            if let Some((classes, _)) = self.classes_and_loads() {
                classes.load_changed(carrier_kind, true, time);
            }
        }
        self.locations.set(mu, at);
        self.record(OccurrenceKind::Unloaded { carrier, mu, at });
        Some(unloaded)
    }

    /// The MU leaves the run with everything it carries, at any depth: a Drain deletes it.
    #[cold]
    #[inline(never)]
    pub(crate) fn delete_load(&mut self, carrier: u32) {
        let Some(loads) = self.loads_mut() else {
            return;
        };
        let deleted = loads.delete_load(carrier);
        for (mu, _) in &deleted {
            self.locations.gone(mu.id);
        }
        let time = self.time;
        if let Some((classes, loads)) = self.classes_and_loads() {
            for (mu, empty) in &deleted {
                let carrier = loads.is_some_and(|loads| loads.capacity(mu.kind()) > 0);
                classes.gone(mu.kind(), carrier, *empty, time);
            }
        }
        if let Some(values) = self.values_mut() {
            for (mu, _) in deleted {
                values.gone(mu.id);
            }
        }
    }

    /// Notes why the object handling the event failed, which the run reports.
    pub(crate) fn fail(&mut self, error: crate::error::RunError) {
        self.extras().failure = Some(error);
    }

    /// Ends the run because a line read a cell for `mu` that has no value (ADR 0044). The object
    /// that read it finishes its event as if the line gave nothing, and an event of no object, at
    /// this time, then reports it: so no path an MU takes has to pass an error on. The first is
    /// the one reported.
    #[cold]
    #[inline(never)]
    pub(crate) fn fail_reading(&mut self, missing: crate::tables::Missing, mu: &crate::flows::MoveableUnit) {
        if self.has_failure() {
            return;
        }
        let Some(tables) = self.tables() else { return };
        let error = tables.missing(missing, mu, self.mu_facts(), self.time);
        self.fail(error);
        self.schedule(EventTemplate { eventtype: EventType::Decided, exec_time: SimTime::ZERO, object_id: NO_OBJECT });
    }

    /// Whether an object noted why it is failing, which the event it queued for that reports.
    pub(crate) fn has_failure(&self) -> bool {
        self.expectations
            .as_ref()
            .is_some_and(|extras| extras.failure.is_some())
    }

    /// Why the object that failed did, if it said.
    pub(crate) fn take_failure(&mut self) -> Option<crate::error::RunError> {
        let failure = self
            .expectations
            .as_mut()
            .and_then(|extras| extras.failure.take());
        self.tidy_extras();
        failure
    }

    /// The time rules of the Station `id`, if it has any.
    pub(crate) fn time_rules(&self, id: u32) -> Option<&crate::rules::Timed> {
        self.expectations.as_ref().and_then(|extras| extras.times.as_ref()).and_then(|times| times.of(id))
    }

    /// The Stations' time rules, to keep or forget their stretches.
    pub(crate) fn times_mut(&mut self) -> Option<&mut crate::rules::TimeTable> {
        self.expectations.as_mut().and_then(|extras| extras.times.as_mut())
    }

    /// Whether anything watches MUs move: recording, user code or a watch.
    fn is_watching(&mut self) -> bool {
        self.beyond_recording = self.hooks.is_some() || self.watches().is_some();
        self.recording != Recording::NOTHING || self.beyond_recording
    }

    /// Whether a Station may have time rules, so whoever hands an MU over decides its time as it
    /// enters (`enter_deciding_time`): one check at each move. Also in a run that only watches,
    /// which then enters every MU that way, to the same effect.
    #[inline(always)]
    pub(crate) fn decides_times(&self) -> bool {
        self.expectations.is_some()
    }

    /// What each watch has seen, in the order the run was given them.
    pub(crate) fn watch_states(&self) -> Vec<crate::watch::WatchState> {
        self.watches().map_or_else(Vec::new, |watches| watches.states().to_vec())
    }

    /// Forgets what the watches saw, as statistics start afresh.
    pub(crate) fn clear_watches(&mut self) {
        if let Some(watches) = self.watches_mut() {
            watches.clear();
        }
    }

    /// Checks the MU entering `to` against its watches, with the step it has and how it lies as it
    /// comes in.
    fn check_watches(&mut self, mu: &crate::flows::MoveableUnit, to: u32, crosswise: bool) {
        let step = self.routing.next_destination(mu);
        let time = self.time;
        // The watches and the values and loads they read, borrowed apart from one another.
        if let Some(extras) = self.expectations.as_deref_mut() {
            if let Some(watches) = extras.watches.as_mut() {
                let facts = crate::rules::MuFacts { values: extras.values.as_ref(), loads: extras.loads.as_ref(), objects: extras.objects.as_ref(), tables: extras.tables.as_ref(), texts: extras.texts.as_ref() };
                watches.check(mu, to, step, crosswise, time, facts);
            }
        }
    }

    /// Records the MU moving from `from` into `to`, about to enter it, and notes the hooks on exit
    /// and entry it sets off (ADR 0029). Calls run after the event, so noting the entry before the
    /// MU is in changes nothing.
    #[inline(always)]
    pub fn moved(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32) {
        self.moved_lying(mu, from, to, false);
    }

    /// The same for an MU handed over by a conveyor, which may lie crosswise as it comes in, having
    /// turned at a cross conveyor (ADR 0034). Every other object passes MUs on lengthwise.
    #[inline(always)]
    pub(crate) fn moved_lying(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32, crosswise: bool) {
        self.locations.set(mu.id, to);
        if self.watching {
            self.record(OccurrenceKind::MuMoved { mu_id: mu.id, from, to });
            if self.beyond_recording {
                self.moved_beyond(mu, from, to, false, crosswise);
            }
        }
    }

    /// Notes what user code and the watches make of a move.
    #[cold]
    #[inline(never)]
    fn moved_beyond(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32, by_code: bool, crosswise: bool) {
        if self.hooks.is_some() {
            self.moved_hooked(mu, from, to, by_code);
        }
        if self.watches().is_some() {
            self.check_watches(mu, to, crosswise);
        }
    }

    /// The same for a move user code made: the MU leaves its object whole at once, whatever
    /// geometry that object has.
    pub(crate) fn moved_by_code(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32) {
        self.locations.set(mu.id, to);
        self.record(OccurrenceKind::MuMoved { mu_id: mu.id, from, to });
        if self.beyond_recording {
            self.moved_beyond(mu, from, to, true, false);
        }
    }

    /// Notes the hooks a move sets off at the trigger points that are now, and keeps those at the
    /// MU's rear for later (`take_rears`), where a conveyor's geometry puts it later: from a conveyor
    /// the move is its booking point crossing the end, its front having crossed as the place was
    /// reserved (`front_crossed`); onto a conveyor from anything else it enters with its booking
    /// point at the start, its front ahead of it.
    #[cold]
    #[inline(never)]
    fn moved_hooked(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32, by_code: bool) {
        use crate::hooks::{ALL_POINTS, BOOKING_POINT, FRONT, REAR};
        let Some(table) = self.hooks.clone() else { return };
        // Moved by code, it leaves its object whole at once.
        let entry_now = if table.is_belt(from) && !by_code {
            BOOKING_POINT
        } else if table.is_belt(to) {
            FRONT | BOOKING_POINT
        } else {
            ALL_POINTS
        };
        let exit_now = if by_code { ALL_POINTS } else { entry_now };
        let later = |now: crate::hooks::Points| ALL_POINTS & !now & REAR;
        self.note_exit(&table, from, mu, to, exit_now, later(exit_now));
        let mut arrived = mu.clone();
        let mut arrival = crate::routing::Arrival::Unrouted;
        if arrived.is_routed() {
            // The MU as it comes in: reaching its next destination moves its plan on.
            arrival = self.routing.arrive(&mut arrived, to);
        }
        // As it changes hands, before its hook on entry, whose action may change the time given.
        self.note_process_time(&table, to, &arrived, arrival);
        self.note_entry(&table, to, &arrived, entry_now, later(entry_now));
    }

    /// Notes the call asking how long the MU entering `object` is worked on, if code gives the
    /// Station's process time (ADR 0044) and the MU's work plan step has no time of its own.
    fn note_process_time(&mut self, table: &crate::hooks::HookTable, object: u32, mu: &crate::flows::MoveableUnit, arrival: crate::routing::Arrival) {
        let Some(function) = table.object(object).process_time else { return };
        if !matches!(arrival, crate::routing::Arrival::OnPlan(Some(_))) {
            self.calls.push_back(crate::hooks::HookCall { function, kind: crate::hooks::CallKind::ProcessTime { object, mu: mu.clone() } });
        }
    }

    /// The same for a carried MU code unloads into `object`, which no move records.
    pub(crate) fn unloaded_into(&mut self, object: u32, mu: &crate::flows::MoveableUnit) {
        let Some(table) = self.hooks.clone() else { return };
        let mut arrived = mu.clone();
        let arrival = if arrived.is_routed() { self.routing.arrive(&mut arrived, object) } else { crate::routing::Arrival::Unrouted };
        self.note_process_time(&table, object, &arrived, arrival);
    }

    /// The front of the MU a conveyor offers has crossed its end: `to` has reserved a place for it
    /// (ADR 0023). Notes the hooks at the front, of the conveyor's exit and `to`'s entry.
    #[cold]
    #[inline(never)]
    pub(crate) fn front_crossed(&mut self, mu: &crate::flows::MoveableUnit, from: u32, to: u32) {
        let Some(table) = self.hooks.clone() else { return };
        self.note_exit(&table, from, mu, to, crate::hooks::FRONT, 0);
        let mut arrived = mu.clone();
        if arrived.is_routed() {
            self.routing.arrive(&mut arrived, to);
        }
        self.note_entry(&table, to, &arrived, crate::hooks::FRONT, 0);
    }

    /// Records a Source creating the MU, and notes the Source's hook on entry, its MU coming into
    /// being (ADR 0029).
    #[inline(always)]
    pub fn created(&mut self, mu: &crate::flows::MoveableUnit, at: u32, duration: SimTime) {
        self.locations.set(mu.id, at);
        if self.watching {
            self.record(OccurrenceKind::MuCreated { mu_id: mu.id, at, duration, kind: mu.kind() });
            if self.hooks.is_some() {
                self.entered_with_hooks(at, mu);
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn entered_with_hooks(&mut self, object: u32, mu: &crate::flows::MoveableUnit) {
        if let Some(table) = self.hooks.clone() {
            self.note_entry(&table, object, mu, crate::hooks::ALL_POINTS, 0);
        }
    }

    /// The MU has left the run, into a Drain.
    #[inline]
    pub fn left_run(&mut self, mu: u32) {
        self.locations.gone(mu);
    }

    /// The object holding the MU, if it is in the run: for a carried MU, the object holding the
    /// carrier at the top of its carriers.
    pub fn location_of(&self, mu: u32) -> Option<u32> {
        match self.locations.of(mu)? {
            crate::locations::CARRIED => self.locations.of(self.loads()?.outermost(mu)),
            object => Some(object),
        }
    }

    /// A starting MU is at `object`, from Init.
    pub(crate) fn starts_at(&mut self, mu: u32, object: u32) {
        self.locations.set(mu, object);
        // A starting MU has no class of its own (kind 0) and carries nothing.
        if self.classes().is_some() {
            self.count_made(&crate::flows::MoveableUnit::starting(mu));
        }
    }

    /// Whether the run has user code, which a conveyor asks before doing anything for its hooks.
    #[inline]
    pub fn has_hooks(&self) -> bool {
        self.hooks.is_some()
    }

    /// Notes the calls of an object's hook on entry for the MU that came in at the trigger points
    /// in `now`, and keeps those in `later` for when its rear crosses, with the distribution where
    /// its moment has moved to the MU's entry: the hook on entry first at each point.
    fn note_entry(&mut self, table: &crate::hooks::HookTable, object: u32, mu: &crate::flows::MoveableUnit, now: crate::hooks::Points, later: crate::hooks::Points) {
        use crate::hooks::{CallKind, HookCall};
        let hooks = table.object(object);
        for at in crate::hooks::TriggerPoint::ALL {
            let bit = at.bit();
            if (now | later) & bit == 0 {
                continue;
            }
            let calls = if now & bit != 0 { &mut self.calls } else { &mut self.rears };
            if let Some(hook) = hooks.on_entry.filter(|hook| hook.triggers.points().any(|point| point == at)) {
                calls.push_back(HookCall { function: hook.function, kind: CallKind::Entry { object, mu: mu.clone(), at } });
            }
            if let (Some(function), Some(moment)) = (hooks.distribution, hooks.distribution_on_entry) {
                if moment == at {
                    calls.push_back(HookCall { function, kind: CallKind::Distribution { object, mu: mu.clone() } });
                }
            }
        }
    }

    /// The same for an object's hook on exit, the MU leaving it for `to`.
    fn note_exit(&mut self, table: &crate::hooks::HookTable, object: u32, mu: &crate::flows::MoveableUnit, to: u32, now: crate::hooks::Points, later: crate::hooks::Points) {
        use crate::hooks::{CallKind, HookCall};
        let Some(hook) = table.object(object).on_exit else { return };
        for at in hook.triggers.points() {
            let bit = at.bit();
            let calls = if now & bit != 0 {
                &mut self.calls
            } else if later & bit != 0 {
                &mut self.rears
            } else {
                continue;
            };
            calls.push_back(HookCall { function: hook.function, kind: CallKind::Exit { object, mu: mu.clone(), at, to } });
        }
    }

    /// The calls at the rear of the MU that moved last, which the conveyor its geometry belongs to
    /// keeps until its rear crosses, then hands back through `note_calls`. Empty without hooks.
    #[inline]
    pub(crate) fn take_rears(&mut self) -> std::collections::VecDeque<crate::hooks::HookCall> {
        if self.rears.is_empty() { std::collections::VecDeque::new() } else { std::mem::take(&mut self.rears) }
    }

    /// Notes calls kept for later, now that their moment has come.
    pub(crate) fn note_calls(&mut self, calls: std::collections::VecDeque<crate::hooks::HookCall>) {
        self.calls.extend(calls);
    }

    /// Whether a call asking about this MU's successor at `object` is already waiting to be made,
    /// noted at the MU's entry where the distribution's moment has moved there.
    pub(crate) fn is_asking(&self, object: u32, mu: u32) -> bool {
        self.calls.iter().any(|call| matches!(&call.kind, crate::hooks::CallKind::Distribution { object: asked, mu: asked_mu } if *asked == object && asked_mu.id == mu))
    }

    /// Notes a call asking which successor gets the MU that wants to leave `object`.
    pub fn ask(&mut self, object: u32, mu: crate::flows::MoveableUnit, function: crate::hooks::HookFunction) {
        self.calls.push_back(crate::hooks::HookCall { function, kind: crate::hooks::CallKind::Distribution { object, mu } });
    }

    /// Notes any call.
    pub(crate) fn note(&mut self, call: crate::hooks::HookCall) {
        self.calls.push_back(call);
    }

    /// Whether calls of user code are waiting to be made.
    #[inline]
    pub fn has_calls(&self) -> bool {
        !self.calls.is_empty()
    }

    /// The next call to make, first noted first.
    pub(crate) fn next_call(&mut self) -> Option<crate::hooks::HookCall> {
        self.calls.pop_front()
    }

    /// Drops the calls not made, after a run error.
    pub(crate) fn drop_calls(&mut self) {
        self.calls.clear();
        self.rears.clear();
    }

    /// The same, reading this model's work plans and destinations.
    pub fn with_routing(mut self, routing: std::sync::Arc<crate::routing::Routing>) -> EventContext {
        self.routing = routing;
        self
    }

    pub fn set_recording(&mut self, recording: Recording) {
        self.recording = recording;
        self.watching = self.is_watching();
    }

    /// Whether the run keeps the decision record (ADR 0030): one check per decision by rules or
    /// code, which only objects with them make.
    #[inline]
    pub(crate) fn records_decisions(&self) -> bool {
        self.recording.keeps(crate::report::OccurrenceType::Decided)
    }

    /// Records a decision: its `Decided` occurrence, and the decision itself beside the
    /// occurrences, in the same order. Only called while the run keeps the decision record.
    pub(crate) fn record_decision(&mut self, decision: crate::decisions::RecordedDecision) {
        self.record(OccurrenceKind::Decided { mu_id: decision.mu, at: decision.object });
        self.extras().decisions.push(decision);
    }

    /// Where the run stops when user code is called.
    pub(crate) fn set_breakpoints(&mut self, breakpoints: Vec<crate::hooks::Breakpoint>) {
        let extras = self.extras();
        extras.break_counts = vec![0; breakpoints.len()];
        extras.breakpoints = breakpoints;
        self.tidy_extras();
    }

    pub(crate) fn set_break_before(&mut self, before: bool) {
        self.extras().break_before = before;
        self.tidy_extras();
    }

    /// Stops the run before the next call, whatever breakpoints say.
    pub(crate) fn stop_at_next_call(&mut self) {
        self.extras().stop_next = true;
    }

    /// Whether any call could stop the run.
    #[inline]
    pub(crate) fn may_break(&self) -> bool {
        self.expectations.as_ref().is_some_and(|extras| !extras.breakpoints.is_empty() || extras.stop_next || extras.resuming)
    }

    pub(crate) fn breaks_before(&self) -> bool {
        self.expectations.as_ref().is_some_and(|extras| extras.break_before)
    }

    /// Whether the run stops at this call, counting it for every breakpoint it matches. The call
    /// it stopped before, made as the run goes on, is neither counted nor stopped at again.
    pub(crate) fn breaks_at(&mut self, call: &crate::hooks::HookCall) -> bool {
        let time = self.time;
        let Some(extras) = self.expectations.as_mut() else { return false };
        if std::mem::take(&mut extras.resuming) {
            return false;
        }
        let mut stops = std::mem::take(&mut extras.stop_next);
        for (breakpoint, count) in extras.breakpoints.iter().zip(extras.break_counts.iter_mut()) {
            if breakpoint.holds_for(call, time) {
                *count += 1;
                stops |= breakpoint.nth.is_none_or(|nth| nth == *count);
            }
        }
        stops
    }

    /// Puts back the call the run stopped before, to be made first as it goes on.
    pub(crate) fn stop_before(&mut self, call: crate::hooks::HookCall) {
        self.calls.push_front(call);
        self.extras().resuming = true;
    }

    /// The call the run stopped before, if it stopped before one.
    pub(crate) fn pending_call(&self) -> Option<&crate::hooks::HookCall> {
        self.calls.front()
    }

    /// Takes the call the run stopped before, to be made on its own.
    pub(crate) fn take_pending_call(&mut self) -> Option<crate::hooks::HookCall> {
        if let Some(extras) = self.expectations.as_mut() {
            extras.resuming = false;
        }
        self.calls.pop_front()
    }

    /// Whether the run keeps user code's log lines.
    #[inline]
    pub(crate) fn keeps_log_lines(&self) -> bool {
        self.recording.keeps(crate::report::OccurrenceType::Logged)
    }

    /// Keeps a log line. Only called while the run keeps them.
    pub(crate) fn keep_log_line(&mut self, line: crate::hooks::LoggedLine) {
        self.extras().logs.push(line);
    }

    /// The log lines kept since they were last taken, in the order they were logged.
    pub(crate) fn take_log_lines(&mut self) -> Vec<crate::hooks::LoggedLine> {
        let Some(extras) = self.expectations.as_mut() else { return Vec::new() };
        let taken = std::mem::take(&mut extras.logs);
        self.tidy_extras();
        taken
    }

    /// The decisions recorded since they were last taken, in the order of their `Decided`
    /// occurrences.
    pub(crate) fn take_decisions(&mut self) -> Vec<crate::decisions::RecordedDecision> {
        let Some(extras) = self.expectations.as_mut() else { return Vec::new() };
        let taken = std::mem::take(&mut extras.decisions);
        self.tidy_extras();
        taken
    }

    /// Keeps this occurrence if the run is recording its kind.
    #[inline]
    pub fn record(&mut self, kind: OccurrenceKind) {
        if self.recording.includes(&kind) {
            self.occurrences.push(Occurrence { time: self.time, kind });
        }
    }

    /// Hands out an MU id that is unique across the whole model.
    pub fn new_mu_id(&mut self) -> u32 {
        let id = self.next_mu_id;
        self.next_mu_id += 1;
        id
    }

    /// How many occurrences it holds, to read those after it later (`occurrences_since`).
    pub(crate) fn occurrence_count(&self) -> usize {
        self.occurrences.len()
    }

    pub(crate) fn occurrences_since(&self, start: usize) -> &[Occurrence] {
        &self.occurrences[start.min(self.occurrences.len())..]
    }

    /// Drops those from `start` on that `kept` doesn't keep: those a run with observers recorded
    /// only for them (ADR 0038).
    pub(crate) fn drop_since(&mut self, start: usize, kept: Recording) {
        let start = start.min(self.occurrences.len());
        if kept == Recording::NOTHING {
            self.occurrences.truncate(start);
        } else {
            let mut at = start;
            for index in start..self.occurrences.len() {
                if kept.includes(&self.occurrences[index].kind) {
                    self.occurrences.swap(at, index);
                    at += 1;
                }
            }
            self.occurrences.truncate(at);
        }
    }

    pub fn take_occurrences(&mut self) -> Vec<Occurrence> {
        std::mem::take(&mut self.occurrences)
    }

    /// Schedules an event, `exec_time` from now. Events at one time run in the order they were
    /// scheduled, so the order of these calls is part of the result.
    #[inline]
    pub fn schedule(&mut self, event: EventTemplate) {
        self.scheduled.push(event);
    }

    /// The events scheduled since this was last called, leaving none. The run hands the list back
    /// through `return_scheduled` once it has queued them, so its memory is kept.
    pub fn take_scheduled(&mut self) -> Vec<EventTemplate> {
        std::mem::take(&mut self.scheduled)
    }

    /// Takes back the list from `take_scheduled`, emptied, to schedule into again.
    pub fn return_scheduled(&mut self, mut list: Vec<EventTemplate>) {
        list.clear();
        self.scheduled = list;
    }
}

/// Which of an object's failure profiles an event is about.
pub type ProfileIndex = u8;

#[derive(Debug, Clone)]
pub enum EventType {
    MUExit(ExitTicket),
    /// A successor has room: `from` is that successor, which the predecessor may now try.
    BlockedRetry { from: u32 },
    /// A random failure of the object's failure profile at this index begins, or ends.
    StartFailure(ProfileIndex),
    EndFailure(ProfileIndex),
    PauseOn,
    PauseOff,
    /// Someone stops a Station by hand, or ends that.
    StopOn,
    StopOff,
    /// One of a conveyor's own events, for the plan it was queued in.
    Conveyor(crate::materialflow_objects::conveyor::ConveyorTicket),
    /// User code answered which successor gets the object's MU (ADR 0029): it tries to pass it on.
    /// The run hands an answer over at once, outside the queue. Queued only at the current time,
    /// after code took out an MU the object held by its answer, so its next MU is offered on.
    Decided,
    /// A Source waiting for an order looks at its order list again: the next one's start has come,
    /// or the list has changed (ADR 0044).
    OrderDue,
    /// A timer user code started: the run calls `function` with `data`. Queued for no object.
    Timer { function: u32, data: u32 },
}

/// The object id a timer is queued for, and the end of a run that failed reading a table, which no
/// object has.
pub const NO_OBJECT: u32 = u32::MAX;

/// An event an object wants to happen, `exec_time` from now.
#[derive(Debug, Clone)]
pub struct EventTemplate {
    pub eventtype: EventType,
    pub exec_time: SimTime,
    pub object_id: u32,
}

/// An event in the queue. It is on the per-event path, so it stays at 32 bytes.
#[derive(Clone, Debug)]
pub struct ScheduledEvent {
    pub time: SimTime,
    pub seq: u64,
    pub object_id: u32,
    pub eventtype: EventType,
}

impl PartialEq for ScheduledEvent {
    fn eq(&self, other: &Self) -> bool {
        self.time == other.time && self.seq == other.seq
    }
}
impl Eq for ScheduledEvent {}

impl PartialOrd for ScheduledEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScheduledEvent {
    /// The earliest time comes first. At one time, retries come before everything else, so
    /// those already waiting get a free successor before anything else can reach it. Within
    /// each of those two groups, events run in the order they were queued.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .time
            .cmp(&self.time)
            .then_with(|| self.is_retry().cmp(&other.is_retry()))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl ScheduledEvent {
    fn is_retry(&self) -> bool {
        matches!(self.eventtype, EventType::BlockedRetry { .. })
    }
}

