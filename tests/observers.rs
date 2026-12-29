//! Observers (ADR 0038, as amended on 2026-12-17): rows of user code, each called when the
//! attribute it observes changes, with the old and new value, tested at the run's seam with code
//! written in Rust, as `hooks.rs` tests the other hooks.

use std::sync::{Arc, Mutex};

use crabsim::random_numbers::Distribution;
use crabsim::rules::StateName;
use crabsim::{
    Breakpoint, CallKind, Capacity, EventType, FailureProfile, HookCall, HookError, HookRun, Hooks, ModelDescription, MuKind, ObjectHooks, Observed, Observer, Row,
    Recording, RunError, SimTime, SimulationRun, Value,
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

/// One observer's call as logged: time in seconds, object, attribute, old and new value.
type Seen = (u64, u32, Observed, Value, Value);

fn changes(log: &Arc<Mutex<Vec<(SimTime, HookCall)>>>) -> Vec<Seen> {
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|(time, call)| match &call.kind {
            CallKind::Changed { object, attribute, old, new, .. } => Some((time.as_millis() / 1000, *object, *attribute, *old, *new)),
            _ => None,
        })
        .collect()
}

fn rows(attributes: &[Observed]) -> Observer {
    Observer::new(attributes.iter().map(|&attribute| Row { attribute, function: OBSERVE }))
}

fn observing(model: &mut ModelDescription, object: u32, attributes: &[Observed]) {
    let observer = model.add_observer(rows(attributes));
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

const ON: (Value, Value) = (Value::Bool(false), Value::Bool(true));
const OFF: (Value, Value) = (Value::Bool(true), Value::Bool(false));

#[test]
fn a_yes_no_state_calls_only_as_it_turns_and_a_stop_by_hand_reads_as_failed() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    observing(&mut model, mill, &[Observed::Is(StateName::Failed), Observed::Is(StateName::Paused)]);
    let mut run = model.build(0);
    run.init().unwrap();
    // Stopped by hand, it reads as failed; paused under the stop, failed is what it reads, so
    // paused turns on only once the stop ends.
    run.schedule_event(secs(12), EventType::StopOn, mill).unwrap();
    run.schedule_event(secs(15), EventType::PauseOn, mill).unwrap();
    run.schedule_event(secs(18), EventType::StopOff, mill).unwrap();
    run.schedule_event(secs(30), EventType::PauseOff, mill).unwrap();
    run.advance_to(secs(60)).unwrap();
    let failed = Observed::Is(StateName::Failed);
    let paused = Observed::Is(StateName::Paused);
    assert_eq!(
        changes(&log),
        vec![(12, mill, failed, ON.0, ON.1), (18, mill, failed, OFF.0, OFF.1), (18, mill, paused, ON.0, ON.1), (30, mill, paused, OFF.0, OFF.1)]
    );
}

#[test]
fn rows_get_the_old_and_new_value_typed_each_object_in_a_fixed_order() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    // Listed out of order: the calls follow the left state, the entered state, state, mus.
    observing(&mut model, mill, &[Observed::Mus, Observed::State, Observed::Is(StateName::Idle), Observed::Is(StateName::Busy), Observed::ProcessTime]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    let (idle, busy) = (Value::State(StateName::Idle), Value::State(StateName::Busy));
    assert_eq!(
        changes(&log),
        vec![
            (10, mill, Observed::Is(StateName::Idle), OFF.0, OFF.1),
            (10, mill, Observed::Is(StateName::Busy), ON.0, ON.1),
            (10, mill, Observed::State, idle, busy),
            (10, mill, Observed::Mus, Value::Int(0), Value::Int(1)),
            (14, mill, Observed::Is(StateName::Busy), OFF.0, OFF.1),
            (14, mill, Observed::Is(StateName::Idle), ON.0, ON.1),
            (14, mill, Observed::State, busy, idle),
            (14, mill, Observed::Mus, Value::Int(1), Value::Int(0)),
        ]
    );
}

#[test]
fn an_mu_moved_from_one_object_to_the_next_calls_the_one_it_left_first() {
    // Two Stations in a row, the second observed with a smaller id than the first, so id order
    // would call it first.
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let second = station(&mut model, 4);
    let first = station(&mut model, 2);
    let drain = model.add_drain();
    for (from, to) in [(source, first), (first, second), (second, drain)] {
        model.connect(from, to);
    }
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    observing(&mut model, first, &[Observed::Mus]);
    observing(&mut model, second, &[Observed::Mus]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(13)).unwrap();
    let at_twelve: Vec<u32> = changes(&log).into_iter().filter(|seen| seen.0 == 12).map(|seen| seen.1).collect();
    assert_eq!(at_twelve, [first, second], "the MU leaves the first Station for the second at 12 s");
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
    let blocked = Observed::Is(StateName::Blocked);
    observing(&mut model, first, &[blocked]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    // The first MU reaches the slow Station at 2 s; the second is done at 3 s and waits until 12 s,
    // when the third comes in, done and waiting again at 13 s.
    assert_eq!(changes(&log), vec![(3, first, blocked, ON.0, ON.1), (12, first, blocked, OFF.0, OFF.1), (13, first, blocked, ON.0, ON.1)]);
}

#[test]
fn only_the_net_change_of_a_call_calls_and_a_change_undone_calls_nothing() {
    let (mut model, mill) = line();
    let code = Code::new(move |call, run| {
        if matches!(call.kind, CallKind::Lifecycle(crabsim::Lifecycle::AfterInit)) {
            run.call_at(secs(11), TIMER, 0).unwrap();
            run.call_at(secs(30), TIMER, 1).unwrap();
        }
        if let CallKind::Timer { data } = call.kind {
            if data == 0 {
                // Busy, failed, then paused: busy and paused call, failed doesn't.
                run.stop(mill, true).unwrap();
                run.pause(mill, true).unwrap();
                run.stop(mill, false).unwrap();
            } else {
                // Paused, failed and paused again: nothing.
                run.stop(mill, true).unwrap();
                run.stop(mill, false).unwrap();
            }
        }
    });
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    model.set_lifecycle_hook(crabsim::Lifecycle::AfterInit, Some(TIMER));
    let (busy, failed, paused) = (Observed::Is(StateName::Busy), Observed::Is(StateName::Failed), Observed::Is(StateName::Paused));
    observing(&mut model, mill, &[busy, failed, paused, Observed::State]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(40)).unwrap();
    assert_eq!(
        changes(&log),
        vec![
            (10, mill, busy, ON.0, ON.1),
            (10, mill, Observed::State, Value::State(StateName::Idle), Value::State(StateName::Busy)),
            (11, mill, busy, OFF.0, OFF.1),
            (11, mill, paused, ON.0, ON.1),
            (11, mill, Observed::State, Value::State(StateName::Busy), Value::State(StateName::Paused)),
        ]
    );
}

#[test]
fn changes_made_by_code_call_in_the_order_code_made_them() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let low = station(&mut model, 4);
    let high = station(&mut model, 4);
    let drain = model.add_drain();
    for (from, to) in [(source, low), (low, high), (high, drain)] {
        model.connect(from, to);
    }
    let code = Code::new(move |call, run| {
        if matches!(call.kind, CallKind::Lifecycle(crabsim::Lifecycle::AfterInit)) {
            run.call_at(secs(5), TIMER, 0).unwrap();
        }
        if matches!(call.kind, CallKind::Timer { .. }) {
            // The higher id first, then a process time, which no occurrence names, then the lower.
            run.stop(high, true).unwrap();
            run.set_process_time(low, secs(6)).unwrap();
            run.stop(low, true).unwrap();
        }
    });
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    model.set_lifecycle_hook(crabsim::Lifecycle::AfterInit, Some(TIMER));
    observing(&mut model, low, &[Observed::Is(StateName::Failed), Observed::ProcessTime]);
    observing(&mut model, high, &[Observed::Is(StateName::Failed)]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(6)).unwrap();
    let failed = Observed::Is(StateName::Failed);
    // The low Station's two rows come together, where code first changed it, by its process time.
    assert_eq!(
        changes(&log),
        vec![(5, high, failed, ON.0, ON.1), (5, low, failed, ON.0, ON.1), (5, low, Observed::ProcessTime, Value::Time(secs(4)), Value::Time(secs(6)))]
    );
}

#[test]
fn an_intervention_changing_a_process_time_calls_as_the_run_goes_on() {
    let (mut model, mill) = line();
    let code = Code::quiet();
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    observing(&mut model, mill, &[Observed::ProcessTime]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(5)).unwrap();
    run.set_process_time(mill, secs(8)).unwrap();
    run.advance_to(secs(6)).unwrap();
    assert_eq!(changes(&log), vec![(5, mill, Observed::ProcessTime, Value::Time(secs(4)), Value::Time(secs(8)))]);
}

#[test]
fn what_code_does_in_a_call_between_two_events_happens_then() {
    let (mut model, mill) = line();
    model.set_hooks(Box::new(Code::new(move |call, run| {
        if matches!(call.kind, CallKind::Changed { .. }) {
            run.pause(mill, true).unwrap();
        }
    })));
    observing(&mut model, mill, &[Observed::ProcessTime]);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    run.init().unwrap();
    run.advance_to(secs(5)).unwrap();
    run.set_process_time(mill, secs(8)).unwrap();
    let occurrences = run.advance_to(secs(6)).unwrap();
    assert_eq!(occurrences.iter().map(|o| o.time).collect::<Vec<_>>(), [secs(5)], "{occurrences:?}");
    assert_eq!(run.state().objects[mill as usize].statistics.time_paused, secs(1));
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
    observing(&mut model, buffer, &[Observed::Is(StateName::Busy)]);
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
    observing(&mut model, mill, &[Observed::State, Observed::Mus]);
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
fn an_mu_classs_row_calls_when_code_sets_its_value_with_the_old_and_new_value() {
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
    let observer = model.add_observer(rows(&[Observed::Attribute(ORDER)]));
    model.set_mu_kind_observer(part, Some(observer));
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(12)).unwrap();
    // 0 to 1, 1 to 1 (no change), 1 to 5, at the Station holding it.
    let order = Observed::Attribute(ORDER);
    assert_eq!(changes(&log), vec![(10, mill, order, Value::Number(0.0), Value::Number(1.0)), (10, mill, order, Value::Number(1.0), Value::Number(5.0))]);
    let called = log.lock().unwrap().iter().find_map(|(_, call)| match &call.kind {
        CallKind::Changed { mu, .. } => mu.as_ref().map(|mu| mu.id),
        _ => None,
    });
    assert_eq!(called, Some(1), "with the MU");
}

#[test]
fn an_mu_attribute_set_by_code_calls_among_the_objects_code_changed_in_order() {
    const ORDER: u16 = 0;
    let mut model = ModelDescription::new();
    let part = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.declare_attribute(part, ORDER, 0.0);
    let source = model.add_source(secs(10));
    model.set_mu_kind(source, part);
    let mill = station(&mut model, 4);
    let other = station(&mut model, 4);
    let drain = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, drain);
    model.connect(other, drain);
    const ON_ENTRY: u32 = 2;
    let code = Code::new(move |call, run| {
        if let CallKind::Entry { mu, object, .. } = &call.kind {
            if *object == mill {
                run.stop(other, true).unwrap();
                run.set_mu_value(mu.id, ORDER, 3.0).unwrap();
                run.stop(mill, true).unwrap();
            }
        }
    });
    let log = code.log.clone();
    model.set_hooks(Box::new(code));
    let mill_rows = model.add_observer(rows(&[Observed::Is(StateName::Failed)]));
    model.set_object_hooks(mill, ObjectHooks { on_entry: Some(crabsim::Hook::new(ON_ENTRY)), on_change: Some(mill_rows), ..ObjectHooks::default() });
    observing(&mut model, other, &[Observed::Is(StateName::Failed)]);
    let observer = model.add_observer(rows(&[Observed::Attribute(ORDER)]));
    model.set_mu_kind_observer(part, Some(observer));
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(11)).unwrap();
    let order: Vec<(u32, Observed)> = changes(&log).into_iter().map(|seen| (seen.1, seen.2)).collect();
    assert_eq!(order, [(other, Observed::Is(StateName::Failed)), (mill, Observed::Attribute(ORDER)), (mill, Observed::Is(StateName::Failed))]);
}

#[test]
fn a_breakpoint_on_one_row_stops_only_at_that_rows_calls() {
    let (mut model, mill) = line();
    model.set_hooks(Box::new(Code::quiet()));
    let failed = Observed::Is(StateName::Failed);
    observing(&mut model, mill, &[Observed::State, Observed::Mus, failed]);
    let mut run = model.build(0);
    run.init().unwrap();
    run.set_breakpoints(vec![Breakpoint { object: Some(mill), attribute: Some(failed), ..Breakpoint::default() }]);
    run.schedule_event(secs(25), EventType::StopOn, mill).unwrap();
    // State and MUs change at 10 s, 14 s and 20 s without stopping.
    let stop = run.advance_to(secs(60)).unwrap_err();
    let RunError::Breakpoint(hit) = stop.error else { panic!("{:?}", stop.error) };
    assert_eq!(hit.time, secs(25));
    assert!(matches!(hit.call.kind, CallKind::Changed { attribute, new: Value::Bool(true), .. } if attribute == failed), "{:?}", hit.call);
}

#[test]
fn a_model_without_observers_runs_as_before() {
    let (model, _) = line();
    let mut plain = model.build(0);
    plain.init().unwrap();
    plain.advance_to(secs(100)).unwrap();
    let (mut observed, mill) = line();
    observed.set_hooks(Box::new(Code::quiet()));
    observing(&mut observed, mill, &[Observed::State]);
    let mut run: SimulationRun = observed.build(0);
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    assert_eq!(format!("{:?}", plain.state().objects), format!("{:?}", run.state().objects), "observing changes nothing in the run");
}

#[test]
fn an_observed_object_changed_by_another_objects_event_calls_as_if_every_object_were_looked_at() {
    // Each object observed, in a line where failures block and starve them: a Source's MU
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
    for object in [source, failing, buffer, slow, belt, multi, drain] {
        observing(&mut model, object, &[Observed::State, Observed::Mus, Observed::ProcessTime]);
    }
    let mut run = model.build(3);
    run.init().unwrap();
    run.advance_to(secs(6 * 3600)).unwrap();
    let calls = log.lock().unwrap();
    for object in [failing, buffer, slow, belt, multi] {
        let mus = calls.iter().filter(|(_, call)| matches!(call.kind, CallKind::Changed { object: at, attribute: Observed::Mus, .. } if at == object)).count();
        assert!(mus > 100, "object {object} saw its MUs change {mus} times");
    }
}
