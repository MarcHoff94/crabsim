//! Observers (ADR 0038, as amended on 2026-12-17): user code called when an attribute it observes
//! changes, rather than code asking on a timer. An observer is rows, each an attribute and the
//! function called at every change of it with the old and new value: an object's state as a whole,
//! each of its states as yes/no, the MUs it holds and its process time; an MU class's attributes.
//!
//! An object's values change only at events or by an action of code, so a run with observed
//! objects looks at them after every event and after every call of code, comparing each with what
//! it was, so a value that changes and changes back calls nothing. After an event it looks only at
//! those the event reported something about (`Observing::note_reported`): its own object and those
//! its occurrences name, which a run with observers records whatever else it records
//! (`Recording::CHANGES`), dropping after the event those it wasn't asked for. Calls follow the
//! order the objects changed in: object by object in the order the event's occurrences first name
//! them, the event's own object where first named or first, each object's rows in a fixed order
//! (the state it left, the state it entered, `state`, `mus`, `process_time`). After a call of code
//! it looks at the objects in the order the code changed them, as its occurrences and the process
//! times it set tell (`Observing::look_after_code`), then at every other, so nothing is assumed
//! about what code reaches. A run without observed objects keeps `None` and pays one check of it
//! per event. An MU's attribute changes only by code's `set_mu_value`, which asks
//! `mu_value_changed`, and an object's own only by an action too, which asks
//! `object_value_changed` (ADR 0044). Nothing calls at Init or as an MU is made: only changes after them.

use crate::hooks::{CallKind, HookCall, HookTable, Observed, Observer, ObserverId, Value};
use crate::materialflow_objects::flows::EventInterface;
use crate::materialflow_objects::model_object::ModelObject;
use crate::report::Occurrence;
use crate::rules::StateName;
use crate::statistics::MachineState;
use crate::time::SimTime;

/// What an observed object's values were when last looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Values {
    state: StateName,
    mus: usize,
    process_time: Option<SimTime>,
}

impl Values {
    pub(crate) fn of(object: &ModelObject) -> Values {
        let glance = object.glance();
        Values { state: StateName::of(MachineState::of(glance.interrupted, &glance.process)), mus: glance.held, process_time: object.process_time() }
    }
}

/// One observed object.
#[derive(Debug, Clone)]
struct Watched {
    object: u32,
    observer: ObserverId,
    values: Values,
}

/// Something code changed during a call, at the number of occurrences recorded by then: a
/// Station's process time, which no occurrence names, or an MU's or object's attribute, whose call takes its
/// place among the objects' in the order code made the changes.
#[derive(Debug, Clone)]
enum ByCode {
    ProcessTime(u32),
    Call(HookCall),
}

/// What `look_after_code` does next: look at an observed object, by its place, or make an MU
/// attribute's call.
#[derive(Debug, Clone)]
enum Step {
    Look(u32),
    Call(HookCall),
}

/// The observed objects of a run, made only for a run that has some. Cloned with the run for a
/// checkpoint.
#[derive(Debug, Clone)]
pub(crate) struct Observing {
    watched: Vec<Watched>,
    /// Whether the values were taken since Init: before, a look calls nothing.
    live: bool,
    /// Each object's place in `watched`, by id, `NOT_WATCHED` for one not observed.
    place: Vec<u32>,
    /// The places of the observed objects an event reported on, in the order it first named them,
    /// kept between events for its memory.
    reported: Vec<u32>,
    /// By place, the round in which it was last taken note of, so each is taken once a round.
    noted: Vec<u32>,
    round: u32,
    /// What code changed during the call being made, in order, with the number of occurrences by
    /// then (`ByCode`).
    by_code: Vec<(usize, ByCode)>,
    /// What `look_after_code` does, kept between calls for its memory.
    steps: Vec<Step>,
}

const NOT_WATCHED: u32 = u32::MAX;

impl Observing {
    /// For the objects the table gives observers, if any.
    pub(crate) fn new(table: &HookTable, objects: &[ModelObject]) -> Option<Box<Observing>> {
        let watched: Vec<Watched> = table
            .observed_objects()
            .filter_map(|(object, observer)| Some(Watched { object, observer, values: Values::of(objects.get(object as usize)?) }))
            .collect();
        let mut place = vec![NOT_WATCHED; objects.len()];
        for (at, watched) in watched.iter().enumerate() {
            place[watched.object as usize] = at as u32;
        }
        let noted = vec![0; watched.len()];
        (!watched.is_empty()).then(|| Box::new(Observing { watched, live: false, place, reported: Vec::new(), noted, round: 0, by_code: Vec::new(), steps: Vec::new() }))
    }

    /// Takes every value as it is, calling nothing: at the end of Init.
    pub(crate) fn settle(&mut self, objects: &[ModelObject]) {
        for watched in &mut self.watched {
            watched.values = Values::of(&objects[watched.object as usize]);
        }
        self.by_code.clear();
        self.steps.clear();
        self.live = true;
    }

    /// About how many bytes it takes, for a checkpoint's size.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Observing>()
            + self.watched.len() * size_of::<Watched>()
            + size_of::<u32>() * (self.place.len() + self.reported.capacity() + self.noted.len())
            + self.by_code.capacity() * size_of::<(usize, ByCode)>()
            + self.steps.capacity() * size_of::<Step>()
    }

    /// No longer live, until the next Init settles it: at Reset.
    pub(crate) fn sleep(&mut self) {
        self.live = false;
        self.by_code.clear();
        self.steps.clear();
    }

    /// A round of taking note of objects, each at most once in it.
    fn next_round(&mut self) {
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.noted.fill(0);
            self.round = 1;
        }
    }

    /// The object's place in `watched`, if it is observed and not taken note of yet this round,
    /// which it then is.
    #[inline]
    fn take_note(&mut self, object: u32) -> Option<u32> {
        let at = self.place.get(object as usize).copied().filter(|&at| at != NOT_WATCHED)?;
        let noted = &mut self.noted[at as usize];
        if *noted == self.round {
            return None;
        }
        *noted = self.round;
        Some(at)
    }

    /// Takes note of the observed objects among `object`, the event's own, and those its
    /// occurrences name, in the order they first name them, `object` first if none does, for
    /// `look_reported`.
    pub(crate) fn note_reported(&mut self, object: u32, occurrences: &[Occurrence]) {
        self.next_round();
        for occurrence in occurrences {
            for named in occurrence.kind.objects().into_iter().flatten() {
                if let Some(at) = self.take_note(named) {
                    self.reported.push(at);
                }
            }
        }
        if let Some(at) = self.take_note(object) {
            self.reported.insert(0, at);
        }
    }

    /// Notes a call for each row whose attribute changed since the last look, after an event:
    /// only at the observed objects `note_reported` took note of, which are the only ones it
    /// changed, in its order.
    pub(crate) fn look_reported(&mut self, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
        if !self.live || self.reported.is_empty() {
            self.reported.clear();
            return;
        }
        for &place in &self.reported {
            look_at(&mut self.watched[place as usize], table, objects, note);
        }
        self.reported.clear();
        // Every object the event changed was reported: none it didn't report has changed.
        #[cfg(debug_assertions)]
        for watched in &self.watched {
            debug_assert_eq!(Values::of(&objects[watched.object as usize]), watched.values, "object {} changed in an event that reported nothing about it", watched.object);
        }
    }

    /// Code set a Station's process time, with `count` occurrences recorded by then.
    pub(crate) fn process_time_set_by_code(&mut self, count: usize, object: u32) {
        if self.live {
            self.by_code.push((count, ByCode::ProcessTime(object)));
        }
    }

    /// Code changed an MU's or an object's attribute, which makes `call`, with `count` occurrences recorded by
    /// then.
    pub(crate) fn called_by_code(&mut self, count: usize, call: HookCall) {
        if self.live {
            self.by_code.push((count, ByCode::Call(call)));
        }
    }

    /// Puts in order what code changed during a call, an intervention or anything else, for
    /// `look_after_code`: the objects the code changed, in the order it first changed them, which
    /// `occurrences`, those recorded since the call began at `start`, and the changes `by_code`
    /// kept tell.
    pub(crate) fn order_after_code(&mut self, start: usize, occurrences: &[Occurrence]) {
        self.next_round();
        let mut by_code = std::mem::take(&mut self.by_code);
        let mut pending = by_code.drain(..).peekable();
        let mut steps = std::mem::take(&mut self.steps);
        for (index, occurrence) in occurrences.iter().enumerate() {
            while let Some((_, change)) = pending.next_if(|(count, _)| *count <= start + index) {
                self.step(change, &mut steps);
            }
            for named in occurrence.kind.objects().into_iter().flatten() {
                if let Some(at) = self.take_note(named) {
                    steps.push(Step::Look(at));
                }
            }
        }
        for (_, change) in pending {
            self.step(change, &mut steps);
        }
        self.by_code = by_code;
        self.steps = steps;
    }

    fn step(&mut self, change: ByCode, steps: &mut Vec<Step>) {
        match change {
            ByCode::ProcessTime(object) => steps.extend(self.take_note(object).map(Step::Look)),
            ByCode::Call(call) => steps.push(Step::Call(call)),
        }
    }

    /// Notes a call for each row whose attribute changed since the last look, after a call of
    /// code, an intervention or anything else: first in the order `order_after_code` worked out,
    /// then every other observed object, in id order, so nothing is assumed about what code
    /// reaches.
    pub(crate) fn look_after_code(&mut self, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
        let mut steps = std::mem::take(&mut self.steps);
        if self.live {
            for step in steps.drain(..) {
                match step {
                    Step::Look(at) => look_at(&mut self.watched[at as usize], table, objects, note),
                    Step::Call(call) => note(call),
                }
            }
            for at in 0..self.watched.len() {
                if self.noted[at] != self.round {
                    look_at(&mut self.watched[at], table, objects, note);
                }
            }
        }
        steps.clear();
        self.steps = steps;
    }
}

/// Notes a call for each of the object's rows whose attribute changed since its last look: the
/// state it left, the state it entered, `state`, `mus` and `process_time`, in that order.
#[inline]
fn look_at(watched: &mut Watched, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
    let now = Values::of(&objects[watched.object as usize]);
    let before = watched.values;
    if now == before {
        return;
    }
    watched.values = now;
    let observer = table.observer(watched.observer);
    let object = watched.object;
    let mut call = |attribute: Observed, old: Value, new: Value| {
        if let Some(function) = observer.function(attribute) {
            note(HookCall { function, kind: CallKind::Changed { object, mu: None, attribute, old, new } });
        }
    };
    if before.state != now.state {
        call(Observed::Is(before.state), Value::Bool(true), Value::Bool(false));
        call(Observed::Is(now.state), Value::Bool(false), Value::Bool(true));
        call(Observed::State, Value::State(before.state), Value::State(now.state));
    }
    if before.mus != now.mus {
        call(Observed::Mus, Value::Int(before.mus as i64), Value::Int(now.mus as i64));
    }
    if let (Some(old), Some(new)) = (before.process_time, now.process_time) {
        if old != new {
            call(Observed::ProcessTime, Value::Time(old), Value::Time(new));
        }
    }
}

/// The call an object's own attribute changing from `before` to `after` makes (ADR 0044), if its
/// observer has a row on the attribute.
pub(crate) fn object_value_changed(observer: &Observer, object: u32, attribute: crate::attributes::AttributeId, before: f64, after: f64) -> Option<HookCall> {
    if before == after {
        return None;
    }
    let attribute = Observed::Attribute(attribute);
    let function = observer.function(attribute)?;
    Some(HookCall { function, kind: CallKind::Changed { object, mu: None, attribute, old: Value::Number(before), new: Value::Number(after) } })
}

/// The call an MU's attribute changing from `before` to `after` makes, the MU held or carried by
/// `object`, if its class's observer has a row on the attribute.
pub(crate) fn mu_value_changed(observer: &Observer, object: u32, mu: &crate::flows::MoveableUnit, attribute: crate::attributes::AttributeId, before: f64, after: f64) -> Option<HookCall> {
    if before == after {
        return None;
    }
    let attribute = Observed::Attribute(attribute);
    let function = observer.function(attribute)?;
    Some(HookCall { function, kind: CallKind::Changed { object, mu: Some(mu.clone()), attribute, old: Value::Number(before), new: Value::Number(after) } })
}
