//! Findings (ADR 0030, amended 2026-12-08, spec issue 253): a gridlock is a cycle of objects at a
//! run's end, each blocked by the next, all full and none interrupted, found from the end state
//! alone, with when it began found by running the observation again.

use crabsim::findings::{gridlocks, when_began};
use crabsim::random_numbers::Distribution;
use crabsim::{FailureProfile, ModelDescription, Side, SimTime};

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

fn end_state(model: &ModelDescription, until: SimTime) -> crabsim::RunState {
    let mut run = model.build_deterministic(0);
    run.init().unwrap();
    run.advance_to(until).unwrap();
    run.state()
}

/// A Source feeding A, A passing to B and B back to A: once both hold an MU, each waits for the
/// other for good, and the Source waits behind them.
fn two_station_loop() -> (ModelDescription, u32, u32, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let a = model.add_station(secs(2), never());
    let b = model.add_station(secs(3), never());
    model.connect(source, a);
    model.connect(a, b);
    model.connect(b, a);
    (model, source, a, b)
}

#[test]
fn two_stations_waiting_for_each_other_are_a_gridlock_without_the_source_behind_them() {
    let (model, source, a, b) = two_station_loop();

    let state = end_state(&model, secs(100));
    let found = gridlocks(&state);

    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].objects, [a, b]);
    assert!(!found[0].objects.contains(&source), "the Source only waits behind the cycle");
    let held: Vec<u32> = [a, b].iter().flat_map(|&id| state.objects[id as usize].contents.clone()).collect();
    assert_eq!(found[0].mus, held);
    assert_eq!(found[0].mus.len(), 2);
    assert_eq!(found[0].began, None, "only `when_began` finds when");
}

#[test]
fn when_a_gridlock_began_is_the_last_move_or_finished_work_in_it() {
    let (model, _, a, b) = two_station_loop();
    let end = secs(100);
    let mut found = gridlocks(&end_state(&model, end));

    when_began(&model, 0, true, SimTime::ZERO, end, &mut found);

    let began = found[0].began.expect("found");
    assert!(began > SimTime::ZERO && began < end, "{began:?}");
    // At that moment the cycle held what it holds at the end.
    let then = end_state(&model, began);
    let now = end_state(&model, end);
    for id in [a, b] {
        assert_eq!(then.objects[id as usize].contents, now.objects[id as usize].contents);
    }
    // A moment before, it wasn't stuck yet: something in it still moved or worked.
    let before = end_state(&model, began.saturating_sub(SimTime::from_millis(1)));
    assert!(gridlocks(&before).is_empty());
}

#[test]
fn a_line_blocked_only_for_a_while_behind_a_slow_station_is_no_gridlock() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let fast = model.add_station(secs(1), never());
    let slow = model.add_station(secs(10), never());
    let drain = model.add_drain();
    model.connect(source, fast);
    model.connect(fast, slow);
    model.connect(slow, drain);

    let state = end_state(&model, secs(95));

    assert_eq!(state.objects[fast as usize].process, crabsim::ProcessState::Blocked, "the test needs something blocked");
    assert!(gridlocks(&state).is_empty());
}

#[test]
fn a_ring_of_conveyors_and_stations_through_a_cross_conveyor_jams_for_good() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let first = model.add_station(secs(1), never());
    let cross = model.add_cross_conveyor(0.6, 0.6, 0.5);
    let second = model.add_station(secs(1), never());
    let belt = model.add_conveyor(3.0, 0.6, 0.5);
    model.connect(source, first);
    model.connect_at(first, None, cross, Some(Side::Back));
    model.connect_at(cross, Some(Side::Front), second, None);
    model.connect(second, belt);
    model.connect(belt, first);

    let state = end_state(&model, secs(600));
    let found = gridlocks(&state);

    assert_eq!(found.len(), 1, "{found:?}");
    let mut objects = found[0].objects.clone();
    objects.sort_unstable();
    assert_eq!(objects, [first, cross, second, belt]);
    assert_eq!(found[0].objects[0], first, "from the lowest id, following who waits for whom");
}

#[test]
fn an_interrupted_object_in_the_cycle_is_no_gridlock_yet() {
    let (model, _, a, _) = two_station_loop();
    let mut run = model.build_deterministic(0);
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    run.schedule_event(secs(100), crabsim::EventType::PauseOn, a).unwrap();
    run.advance_to(secs(101)).unwrap();

    assert!(gridlocks(&run.state()).is_empty());
}
