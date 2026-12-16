//! Observers (ADR 0038): user code called when a value it watches changes, tested at the run's
//! seam with code written in Rust, as `hooks.rs` tests the other hooks.

use std::sync::{Arc, Mutex};

use crabsim::random_numbers::Distribution;
use crabsim::rules::{Compare, StateName};
use crabsim::{
    Capacity, CallKind, EventType, FailureProfile, HookCall, HookError, HookRun, Hooks, ModelDescription, MuKind, ObjectHooks, Observation, Observed, Observer, SimTime,
    SimulationRun, Watching,
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn station(model: &mut ModelDescription, process_secs: u64) -> u32 {
    model.add_station(secs(process_secs), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0))
}

type Script = dyn Fn(&HookCall, &mut HookRun<'_>) + Send + Sync;

/// Code that logs every call with its time, and runs a script for some.
#[derive(Clone)]
struct Code {
    script: Arc<Script>,
    log: Arc<Mutex<Vec<(SimTime, HookCall)>>>,
}

impl Code {
    fn new(script: impl Fn(&HookCall, &mut HookRun<'_>) + Send + Sync + 'static) -> Code {
        Code { script: Arc::new(script), log: Arc::default() }
    }

    fn quiet() -> Code {
        Code::new(|_, _| {})
    }
}

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<crabsim::Decision>, HookError> {
        self.log.lock().unwrap().push((run.time(), call.clone()));
        (self.script)(call, run);
        Ok(None)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

const OBSERVE: u32 = 0;
const TIMER: u32 = 1;

/// The observers' calls logged: time, entry, value and what its condition turned to.
fn changes(log: &Arc<Mutex<Vec<(SimTime, HookCall)>>>) -> Vec<(u64, Option<u16>, Observed, Option<bool>)> {
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|(time, call)| match &call.kind {
            CallKind::Changed { entry, value, holds, .. } => Some((time.as_millis() / 1000, *entry, *value, *holds)),
            _ => None,
        })
        .collect()
}

fn states(states: &[StateName]) -> u16 {
    states.iter().map(|state| state.bit()).fold(0, |all, bit| all | bit)
}

fn observing(model: &mut ModelDescription, object: u32, entries: Vec<Observation>, listed: bool) {
    let observer = model.add_observer(Observer { function: OBSERVE, entries, listed });
    model.set_object_hooks(object, ObjectHooks { on_change: Some(observer), ..ObjectHooks::default() });
}

/// A Source every 10 s, a Station of 4 s and a Drain.
fn line() -> (ModelDescription, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let mill = station(&mut model, 4);
    let drain = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, drain);
    (model, mill)
}

#[test]
fn a_condition_on_the_state_calls_as_it_turns_true_and_false_and_not_in_between() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let down = Watching::States { states: states(&[StateName::Failed, StateName::Paused]), inside: true };
    observing(&mut model, mill, vec![Observation { value: Observed::State, when: down }], true);
    let mut run = model.build(0);
    run.init().unwrap();
    // Stopped by hand, it reads as failed; paused on top of it, it is still down.
    run.schedule_event(secs(12), EventType::StopOn, mill).unwrap();
    run.schedule_event(secs(15), EventType::PauseOn, mill).unwrap();
    run.schedule_event(secs(18), EventType::StopOff, mill).unwrap();
    run.schedule_event(secs(30), EventType::PauseOff, mill).unwrap();
    run.advance_to(secs(60)).unwrap();
    assert_eq!(changes(&log), vec![(12, Some(0), Observed::State, Some(true)), (30, Some(0), Observed::State, Some(false))]);
}

#[test]
fn a_value_watched_bare_calls_at_every_change_and_an_observer_without_a_list_names_no_entry() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let every = |value| Observation { value, when: Watching::Every };
    observing(&mut model, mill, vec![every(Observed::State), every(Observed::Mus), every(Observed::ProcessTime)], false);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(23)).unwrap();
    // MUs come at 10 s and 20 s and leave 4 s later: busy and holding one, then idle and empty.
    assert_eq!(
        changes(&log),
        vec![
            (10, None, Observed::State, None),
            (10, None, Observed::Mus, None),
            (14, None, Observed::State, None),
            (14, None, Observed::Mus, None),
            (20, None, Observed::State, None),
            (20, None, Observed::Mus, None),
        ]
    );
}

#[test]
fn a_station_becoming_blocked_calls_and_so_does_being_free_again() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let first = station(&mut model, 1);
    let slow = station(&mut model, 10);
    let drain = model.add_drain();
    for (from, to) in [(source, first), (first, slow), (slow, drain)] {
        model.connect(from, to);
    }
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let blocked = Watching::States { states: states(&[StateName::Blocked]), inside: true };
    observing(&mut model, first, vec![Observation { value: Observed::State, when: blocked }], true);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    // The first MU reaches the slow Station at 2 s; the second is done at 3 s and waits until 12 s,
    // when the third comes in, done and waiting again at 13 s.
    assert_eq!(
        changes(&log),
        vec![(3, Some(0), Observed::State, Some(true)), (12, Some(0), Observed::State, Some(false)), (13, Some(0), Observed::State, Some(true))]
    );
}

#[test]
fn a_condition_on_the_mus_held_calls_as_it_turns() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let buffer = model.add_buffer(Capacity::Limited(10));
    let slow = station(&mut model, 3);
    let drain = model.add_drain();
    for (from, to) in [(source, buffer), (buffer, slow), (slow, drain)] {
        model.connect(from, to);
    }
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let three = Watching::Compare { compare: Compare::AtLeast, value: 3.0 };
    observing(&mut model, buffer, vec![Observation { value: Observed::Mus, when: three }], true);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(30)).unwrap();
    let calls = changes(&log);
    assert_eq!(calls.len(), 1, "it fills by 2 MUs every 3 s and never empties again: {calls:?}");
    assert_eq!((calls[0].1, calls[0].2, calls[0].3), (Some(0), Observed::Mus, Some(true)));
}

#[test]
fn code_changing_a_process_time_calls_the_observer_after_the_call_that_changed_it() {
    let (mut model, mill) = line();
    let code = Code::new(move |call, run| {
        if matches!(call.kind, CallKind::Lifecycle(crabsim::Lifecycle::AfterInit)) {
            run.call_at(secs(5), TIMER, 0).unwrap();
        }
        if matches!(call.kind, CallKind::Timer { .. }) {
            run.set_process_time(mill, secs(8)).unwrap();
        }
    });
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    model.set_lifecycle_hook(crabsim::Lifecycle::AfterInit, Some(TIMER));
    let slower = Watching::Compare { compare: Compare::Above, value: 6000.0 };
    observing(&mut model, mill, vec![Observation { value: Observed::ProcessTime, when: slower }], true);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(9)).unwrap();
    let all: Vec<String> = log.lock().unwrap().iter().map(|(time, call)| format!("{} {:?}", time.as_millis() / 1000, std::mem::discriminant(&call.kind))).collect();
    assert_eq!(all.len(), 3, "after Init, the timer and the observer: {all:?}");
    assert_eq!(changes(&log), vec![(5, Some(0), Observed::ProcessTime, Some(true))]);
}

#[test]
fn what_holds_at_init_calls_nothing_and_reset_starts_over() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let buffer = model.add_buffer(Capacity::Limited(10));
    let drain = model.add_drain();
    model.connect(source, buffer);
    model.connect(buffer, drain);
    model.set_starting_mus(buffer, &[1, 2]);
    model.set_dwelling_time(buffer, secs(100));
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let some = Watching::Compare { compare: Compare::AtLeast, value: 1.0 };
    observing(&mut model, buffer, vec![Observation { value: Observed::Mus, when: some }], true);
    let mut run = model.build(0);
    for _ in 0..2 {
        run.init().unwrap();
        run.advance_to(secs(50)).unwrap();
        assert!(changes(&log).is_empty(), "it holds MUs from Init on: {:?}", changes(&log));
        run.reset();
    }
}

#[test]
fn a_checkpoint_goes_on_calling_as_the_run_it_was_taken_from() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    observing(&mut model, mill, vec![Observation { value: Observed::State, when: Watching::Every }], true);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(12)).unwrap();
    let mut copy = run.clone();
    let before = changes(&log).len();
    run.advance_to(secs(45)).unwrap();
    let from_run: Vec<_> = changes(&log).split_off(before);
    log.lock().unwrap().truncate(before);
    copy.advance_to(secs(45)).unwrap();
    assert_eq!(changes(&log).split_off(before), from_run);
    assert!(!from_run.is_empty());
}

#[test]
fn an_mu_classs_observer_calls_when_code_sets_its_value() {
    const ORDER: u16 = 0;
    let mut model = ModelDescription::new();
    let part = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.declare_attribute(part, ORDER, 0.0);
    let source = model.add_source(secs(10));
    model.set_mu_kind(source, part);
    let mill = station(&mut model, 4);
    let drain = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, drain);
    const ON_ENTRY: u32 = 2;
    let code = Code::new(move |call, run| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            run.set_mu_value(mu.id, ORDER, 1.0).unwrap();
            run.set_mu_value(mu.id, ORDER, 1.0).unwrap();
            run.set_mu_value(mu.id, ORDER, 5.0).unwrap();
        }
    });
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    model.set_object_hooks(mill, ObjectHooks { on_entry: Some(crabsim::Hook::new(ON_ENTRY)), ..ObjectHooks::default() });
    let entries = vec![
        Observation { value: Observed::Attribute(ORDER), when: Watching::Every },
        Observation { value: Observed::Attribute(ORDER), when: Watching::Compare { compare: Compare::AtLeast, value: 3.0 } },
    ];
    let observer = model.add_observer(Observer { function: OBSERVE, entries, listed: true });
    model.set_mu_kind_observer(part, Some(observer));
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(12)).unwrap();
    // 0 to 1, 1 to 1 (no change), 1 to 5, which crosses 3.
    assert_eq!(changes(&log), vec![(10, Some(0), Observed::Attribute(ORDER), None), (10, Some(0), Observed::Attribute(ORDER), None), (10, Some(1), Observed::Attribute(ORDER), Some(true))]);
    let called = log.lock().unwrap().iter().find_map(|(_, call)| match &call.kind {
        CallKind::Changed { object, mu, .. } => Some((*object, mu.as_ref().map(|mu| mu.id))),
        _ => None,
    });
    assert_eq!(called, Some((mill, Some(1))), "at the Station holding it, with the MU");
}

#[test]
fn a_model_without_observers_runs_as_before() {
    let (model, _) = line();
    let mut plain = model.build(0);
    plain.init().unwrap();
    plain.advance_to(secs(100)).unwrap();
    let (mut observed, mill) = line();
    observed.set_hooks(Box::new(Code::quiet()));
    observing(&mut observed, mill, vec![Observation { value: Observed::State, when: Watching::Every }], true);
    let mut run: SimulationRun = observed.build(0);
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    assert_eq!(format!("{:?}", plain.state().objects), format!("{:?}", run.state().objects), "observing changes nothing in the run");
}

#[test]
fn an_observed_object_changed_by_another_objects_event_calls_as_if_every_object_were_looked_at() {
    // Each object observed bare, in a line where failures block and starve them: a Source's MU
    // enters the Station in the Source's event, a free Station takes from the Buffer in its own,
    // a Conveyor hands over to the MultiStation in the Conveyor's. The run looks after an event
    // only at the objects its occurrences name; a debug build checks that no other changed.
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(5));
    let failing = model.add_station(secs(4), FailureProfile::new(0.8, Distribution::EXPONENTIAL { mean: 120.0 }, 0));
    let buffer = model.add_buffer(Capacity::Limited(3));
    let slow = model.add_station(secs(6), FailureProfile::new(0.9, Distribution::EXPONENTIAL { mean: 60.0 }, 0));
    let belt = model.add_conveyor(6.0, 1.0, 0.5);
    let multi = station(&mut model, 9);
    model.set_station_capacity(multi, 2, crabsim::StartMode::Individual);
    let drain = model.add_drain();
    for (from, to) in [(source, failing), (failing, buffer), (buffer, slow), (slow, belt), (belt, multi), (multi, drain)] {
        model.connect(from, to);
    }
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let every = |value| Observation { value, when: Watching::Every };
    for object in [source, failing, buffer, slow, belt, multi, drain] {
        observing(&mut model, object, vec![every(Observed::State), every(Observed::Mus), every(Observed::ProcessTime)], false);
    }
    let mut run = model.build(3);
    run.init().unwrap();
    run.advance_to(secs(6 * 3600)).unwrap();
    let calls = log.lock().unwrap();
    for object in [failing, buffer, slow, belt, multi] {
        let mus = calls.iter().filter(|(_, call)| matches!(call.kind, CallKind::Changed { object: at, value: Observed::Mus, .. } if at == object)).count();
        assert!(mus > 100, "object {object} saw its MUs change {mus} times");
    }
}
