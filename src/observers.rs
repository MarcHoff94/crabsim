//! Observers (ADR 0038): user code called when a value it watches changes, rather than code
//! asking on a timer. An object's observer watches its state, the MUs it holds and its process
//! time; an MU class's watches each of its MUs' attributes. Each entry of an observer calls at
//! every change of its value, or when its condition turns true or false.
//!
//! An object's values change only at events or by an action of code, so a run with observed
//! objects looks at them after every event and after every call of code, comparing each with what
//! it was. After an event it looks only at those the event touched (`Observing::look_touched`):
//! the event's own object and those it reached through `OtherObjects::get_mut`, which notes them
//! in `Touched`. After a call of code, an intervention or anything else, it looks at all of them
//! (`Observing::look`). A run without them keeps `None` and pays one check of it per event, and
//! one per `get_mut`. An MU's attribute changes only by code's `set_mu_value`, which asks `mu_value_changed`.
//! Nothing calls at Init or as an MU is made: only changes after them.

use crate::hooks::{CallKind, HookCall, HookTable, Observed, Observer, ObserverId, Watching};
use crate::materialflow_objects::model_object::ModelObject;
use crate::materialflow_objects::flows::EventInterface;
use crate::rules::StateName;
use crate::statistics::MachineState;
use crate::time::SimTime;

/// What an observed object's values were when last looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Values {
    state: StateName,
    mus: usize,
    process_time: Option<SimTime>,
}

impl Values {
    fn of(object: &ModelObject) -> Values {
        let glance = object.glance();
        Values { state: StateName::of(MachineState::of(glance.interrupted, &glance.process)), mus: glance.held, process_time: object.process_time() }
    }

    /// The value an entry watches, as its condition reads it: a state as its bit, a time in
    /// milliseconds, and nothing for an object without it.
    fn get(&self, value: Observed) -> f64 {
        match value {
            Observed::State => f64::from(self.state.bit()),
            Observed::Mus => self.mus as f64,
            Observed::ProcessTime => self.process_time.map_or(f64::NAN, |time| time.as_millis() as f64),
            Observed::Attribute(_) => f64::NAN,
        }
    }
}

/// One observed object.
#[derive(Debug, Clone)]
struct Watched {
    object: u32,
    observer: ObserverId,
    values: Values,
    /// Whether each entry's condition held when last looked at.
    holds: Vec<bool>,
}

/// The observed objects of a run, made only for a run that has some. Cloned with the run for a
/// checkpoint.
#[derive(Debug, Clone)]
pub(crate) struct Observing {
    watched: Vec<Watched>,
    /// Whether the values were taken since Init: before, a look calls nothing.
    live: bool,
    /// The observed objects the event in hand touched.
    touched: Touched,
}

/// Which observed objects an event touched, noted as it reaches them, so the look after it reads
/// only those rather than every observed object.
#[derive(Debug, Clone)]
pub(crate) struct Touched {
    /// Each object's place in `Observing::watched`, by id, `NOT_WATCHED` for one not observed.
    place: Vec<u32>,
    /// The places of the observed objects touched since the last look, in the order reached,
    /// perhaps more than once.
    places: Vec<u32>,
}

const NOT_WATCHED: u32 = u32::MAX;

impl Touched {
    /// Notes that the event in hand reached object `id`, which may change it.
    #[inline]
    pub(crate) fn note(&mut self, id: u32) {
        if let Some(&place) = self.place.get(id as usize) {
            if place != NOT_WATCHED {
                self.places.push(place);
            }
        }
    }
}

impl Observing {
    /// For the objects the table gives observers, if any.
    pub(crate) fn new(table: &HookTable, objects: &[ModelObject]) -> Option<Box<Observing>> {
        let watched: Vec<Watched> = table
            .observed_objects()
            .filter_map(|(object, observer)| {
                let values = Values::of(objects.get(object as usize)?);
                Some(Watched { object, observer, values, holds: vec![false; table.observer(observer).entries.len()] })
            })
            .collect();
        let mut place = vec![NOT_WATCHED; objects.len()];
        for (at, watched) in watched.iter().enumerate() {
            place[watched.object as usize] = at as u32;
        }
        (!watched.is_empty()).then(|| Box::new(Observing { watched, live: false, touched: Touched { place, places: Vec::new() } }))
    }

    /// Where the event in hand notes the observed objects it touches.
    pub(crate) fn touched(&mut self) -> &mut Touched {
        &mut self.touched
    }

    /// Takes every value as it is, calling nothing: at the end of Init.
    pub(crate) fn settle(&mut self, table: &HookTable, objects: &[ModelObject]) {
        for watched in &mut self.watched {
            watched.values = Values::of(&objects[watched.object as usize]);
            for (holds, entry) in watched.holds.iter_mut().zip(&table.observer(watched.observer).entries) {
                *holds = entry.when.holds(watched.values.get(entry.value));
            }
        }
        self.live = true;
    }

    /// About how many bytes it takes, for a checkpoint's size.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Observing>()
            + self.watched.iter().map(|watched| size_of::<Watched>() + watched.holds.len()).sum::<usize>()
            + size_of::<u32>() * (self.touched.place.len() + self.touched.places.capacity())
    }

    /// No longer live, until the next Init settles it: at Reset.
    pub(crate) fn sleep(&mut self) {
        self.live = false;
        self.touched.places.clear();
    }

    /// Notes a call for each change since the last look, objects in id order, each one's entries
    /// in their order.
    pub(crate) fn look(&mut self, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
        self.touched.places.clear();
        if !self.live {
            return;
        }
        for watched in &mut self.watched {
            look_at(watched, table, objects, note);
        }
    }

    /// As `look`, after an event on `object`: only at it and the observed objects the event
    /// touched, which are the only ones whose values it can have changed. The calls are the same,
    /// in the same order, since watched objects are in id order.
    pub(crate) fn look_touched(&mut self, object: u32, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
        self.touched.note(object);
        if !self.live || self.touched.places.is_empty() {
            self.touched.places.clear();
            return;
        }
        let mut places = std::mem::take(&mut self.touched.places);
        if places.len() > 1 {
            places.sort_unstable();
            places.dedup();
        }
        for &place in &places {
            look_at(&mut self.watched[place as usize], table, objects, note);
        }
        places.clear();
        self.touched.places = places;
        // Every object the event changed was noted: none it didn't note has changed.
        #[cfg(debug_assertions)]
        for watched in &self.watched {
            debug_assert_eq!(Values::of(&objects[watched.object as usize]), watched.values, "object {} changed in an event that didn't note it", watched.object);
        }
    }
}

/// Notes a call for each of the object's entries whose value changed since its last look.
#[inline]
fn look_at(watched: &mut Watched, table: &HookTable, objects: &[ModelObject], note: &mut impl FnMut(HookCall)) {
    let now = Values::of(&objects[watched.object as usize]);
    if now == watched.values {
        return;
    }
    let observer = table.observer(watched.observer);
    for (index, entry) in observer.entries.iter().enumerate() {
        let (before, after) = (watched.values.get(entry.value), now.get(entry.value));
        if before == after || (before.is_nan() && after.is_nan()) {
            continue;
        }
        let holds = match entry.when {
            Watching::Every => None,
            _ => {
                let holds = entry.when.holds(after);
                if holds == watched.holds[index] {
                    continue;
                }
                watched.holds[index] = holds;
                Some(holds)
            }
        };
        note(call(observer, index, watched.object, None, entry.value, holds));
    }
    watched.values = now;
}

/// The call an entry makes.
fn call(observer: &Observer, index: usize, object: u32, mu: Option<crate::flows::MoveableUnit>, value: Observed, holds: Option<bool>) -> HookCall {
    let entry = observer.listed.then_some(index as u16);
    HookCall { function: observer.function, kind: CallKind::Changed { object, mu, entry, value, holds } }
}

/// The calls an MU's attribute changing from `before` to `after` makes, the MU held or carried by
/// `object`, in the order of its class's observer's entries.
pub(crate) fn mu_value_changed(observer: &Observer, object: u32, mu: &crate::flows::MoveableUnit, attribute: crate::attributes::AttributeId, before: f64, after: f64) -> Vec<HookCall> {
    if before == after {
        return Vec::new();
    }
    let value = Observed::Attribute(attribute);
    observer
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.value == value)
        .filter_map(|(index, entry)| {
            let holds = match entry.when {
                Watching::Every => None,
                _ => {
                    let holds = entry.when.holds(after);
                    if holds == entry.when.holds(before) {
                        return None;
                    }
                    Some(holds)
                }
            };
            Some(call(observer, index, object, Some(mu.clone()), value, holds))
        })
        .collect()
}
