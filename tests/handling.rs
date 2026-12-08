//! A Station's load and unload times (ADR 0034, spec issue 256, PR 1), tested at the run's
//! interface: Init, advance, Reset, then read occurrences and state.

use crabsim::random_numbers::Distribution;
use crabsim::{
    EventType, FailureProfile, ModelDescription, ObjectState, Occurrence, OccurrenceKind, Picture, ProcessState, Recording, RunState, SessionOutput, SimTime, SimulationRun,
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn station(model: &mut ModelDescription, process_secs: u64) -> u32 {
    model.add_station(secs(process_secs), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0))
}

fn object(state: &RunState, id: u32) -> &ObjectState {
    &state.objects[id as usize]
}

/// The model's run from Init to `until`, with every occurrence.
fn run_to(model: &ModelDescription, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// Each MU that moved from `from` to `to`: its id and when, in seconds.
fn moves(occurrences: &[Occurrence], from: u32, to: u32) -> Vec<(u32, u64)> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuMoved { mu_id, from: f, to: t } if f == from && t == to => Some((mu_id, o.time.as_secs())),
            _ => None,
        })
        .collect()
}

/// A Source with an MU every second, a Station with these times, and a Drain.
fn line(load: u64, process: u64, unload: u64) -> (ModelDescription, u32, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let mill = station(&mut model, process);
    model.set_handling_times(mill, secs(load), secs(unload));
    let out = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, out);
    (model, mill, out)
}

#[test]
fn a_station_loads_works_and_unloads_each_mu_in_turn() {
    let (model, mill, out) = line(2, 10, 3);
    let (run, occurrences) = run_to(&model, 150);
    // Each MU leaves 15 s after the one before: 2 s loading, 10 s work, 3 s unloading.
    let left: Vec<u64> = moves(&occurrences, mill, out).iter().map(|&(_, at)| at).collect();
    assert_eq!(&left[..4], &[16, 31, 46, 61]);
    // The work alone is the process time: it starts once loading is over.
    let started: Vec<(u64, SimTime)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::WorkStarted { at, duration, .. } if at == mill => Some((o.time.as_secs(), duration)),
            _ => None,
        })
        .collect();
    assert_eq!(&started[..2], &[(3, secs(10)), (18, secs(10))]);
    let handling: Vec<(u64, bool, SimTime)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::Handling { at, loading, duration, .. } if at == mill => Some((o.time.as_secs(), loading, duration)),
            _ => None,
        })
        .collect();
    assert_eq!(&handling[..3], &[(1, true, secs(2)), (13, false, secs(3)), (16, true, secs(2))]);
    // Its statistics show how much of its time went on handling, in states of their own.
    let statistics = object(&run.state(), mill).statistics;
    assert_eq!(statistics.time_loading + statistics.time_busy + statistics.time_unloading + statistics.time_idle + statistics.time_blocked, secs(150));
    assert_eq!(statistics.time_idle, secs(1));
    // Cycles of 15 s from 1 s: the tenth MU was loaded from 136 s, worked on from 138 s and has
    // been unloading since 148 s.
    assert_eq!(statistics.time_loading, secs(20));
    assert_eq!(statistics.time_busy, secs(100));
    assert_eq!(statistics.time_unloading, secs(29));
}

#[test]
fn without_handling_times_a_station_runs_as_before() {
    let (handled, _, _) = line(0, 10, 0);
    let mut plain = ModelDescription::new();
    let source = plain.add_source(secs(1));
    let mill = station(&mut plain, 10);
    let out = plain.add_drain();
    plain.connect(source, mill);
    plain.connect(mill, out);
    let (a, first) = run_to(&handled, 500);
    let (b, second) = run_to(&plain, 500);
    assert_eq!(first, second);
    assert_eq!(a.state(), b.state());
}

#[test]
fn unloading_begins_only_once_a_successor_takes_the_mu_which_receives_it_meanwhile() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let press = station(&mut model, 5);
    model.set_handling_times(press, SimTime::ZERO, secs(3));
    let mill = station(&mut model, 20);
    let out = model.add_drain();
    model.connect(source, press);
    model.connect(press, mill);
    model.connect(mill, out);
    let (_, occurrences) = run_to(&model, 60);
    // The first MU is done at 6 s and unloaded to the idle Mill by 9 s. The second, done at 14 s,
    // waits blocked until the Mill is free at 29 s, then unloads by 32 s.
    assert_eq!(&moves(&occurrences, press, mill)[..2], &[(1, 9), (2, 32)]);
    let reserved: Vec<u64> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::Reserved { object_id, .. } if object_id == mill => Some(o.time.as_secs()),
            _ => None,
        })
        .collect();
    assert_eq!(&reserved[..2], &[6, 29]);
    // By 40 s: blocked from 14 s to 29 s and, the third MU done at 37 s, since then; the Mill
    // receiving from 6 s to 9 s and 29 s to 32 s.
    let (run, _) = run_to(&model, 40);
    assert_eq!(object(&run.state(), press).statistics.time_blocked, secs(15 + 3));
    assert_eq!(object(&run.state(), mill).statistics.time_receiving, secs(6));
}

#[test]
fn a_stop_makes_loading_wait_but_never_unloading() {
    let (model, mill, out) = line(4, 10, 6);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    // Loading from 1 s to 5 s, stopped from 3 s to 13 s: work starts at 15 s, ends at 25 s.
    run.schedule_event(secs(3), EventType::StopOn, mill).unwrap();
    run.schedule_event(secs(13), EventType::StopOff, mill).unwrap();
    // Unloading from 25 s to 31 s, stopped from 27 s to 40 s: the MU still leaves at 31 s. The
    // next comes in at 40 s and is loaded by 44 s.
    run.schedule_event(secs(27), EventType::StopOn, mill).unwrap();
    run.schedule_event(secs(40), EventType::StopOff, mill).unwrap();
    occurrences.extend(run.advance_to(secs(45)).unwrap());
    let started: Vec<u64> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::WorkStarted { at, .. } if at == mill => Some(o.time.as_secs()),
            _ => None,
        })
        .collect();
    assert_eq!(started, vec![15, 44]);
    assert_eq!(moves(&occurrences, mill, out)[0], (1, 31));
    // Stopped, it took no next MU until 40 s.
    assert_eq!(moves(&occurrences, 0, mill).iter().map(|&(_, at)| at).collect::<Vec<_>>(), vec![1, 40]);
}

#[test]
fn a_station_unloads_onto_a_conveyor_holding_its_start_meanwhile() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let mill = station(&mut model, 4);
    model.set_handling_times(mill, secs(1), secs(2));
    let belt = model.add_conveyor(3.0, 0.6, 0.5);
    let out = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, belt);
    model.connect(belt, out);
    let (run, occurrences) = run_to(&model, 40);
    assert_eq!(moves(&occurrences, mill, belt).iter().map(|&(_, at)| at).take(2).collect::<Vec<_>>(), vec![8, 15]);
    let statistics = object(&run.state(), mill).statistics;
    assert!(statistics.time_unloading > SimTime::ZERO);
}

#[test]
fn reset_returns_a_handling_station_to_its_default_state() {
    let (model, mill, _) = line(2, 10, 3);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut first = run.init().unwrap();
    first.extend(run.advance_to(secs(100)).unwrap());
    let first_state = run.state();
    // Reset mid-loading, then again from the start.
    run.reset();
    let mut second = run.init().unwrap();
    second.extend(run.advance_to(secs(100)).unwrap());
    assert_eq!(first, second);
    assert_eq!(first_state, run.state());
    assert_eq!(object(&first_state, mill).process, run.state().objects[mill as usize].process);
}

#[test]
fn the_picture_shows_loading_and_unloading_as_the_run_does() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let press = station(&mut model, 5);
    model.set_handling_times(press, secs(2), secs(3));
    let mill = station(&mut model, 9);
    let out = model.add_drain();
    model.connect(source, press);
    model.connect(press, mill);
    model.connect(mill, out);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut picture = Picture::new();
    let _ = run.init().unwrap();
    picture.observe(&SessionOutput::State(run.state()));
    let mut seen = Vec::new();
    for step in 1..=600u64 {
        let now = SimTime::from_millis(step * 250);
        let occurrences = run.advance_to(now).unwrap();
        picture.observe(&SessionOutput::Occurrences(occurrences));
        picture.observe(&SessionOutput::ShownTime(now));
        let state = run.state();
        for id in [press, mill] {
            let process = object(&state, id).process.clone();
            assert_eq!(picture.object(id).unwrap().process(), process, "object {id} at {now:?}");
            seen.push(process);
        }
    }
    for state in [ProcessState::Loading, ProcessState::Unloading, ProcessState::Receiving, ProcessState::Blocked] {
        assert!(seen.contains(&state), "never {state:?}");
    }
}

#[test]
fn a_station_with_capacity_has_no_handling_times() {
    let mut model = ModelDescription::new();
    let mill = station(&mut model, 5);
    model.set_handling_times(mill, secs(1), secs(1));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut model = model;
        model.set_station_capacity(mill, 2, crabsim::StartMode::Individual);
    }));
    assert!(refused.is_err());
}
