//! What user code reads of an object without building its report (`glance`, `held_mu`,
//! `statistics_now`) agrees with the report, for every kind of object at every event.

use crabsim::flows::EventInterface;
use crabsim::random_numbers::Distribution;
use crabsim::{
    Assembly, FailureProfile, ModelDescription, MuKind, PartCount, PartEntry, PartsTime,
    ProcessState, Select, SimTime, Start, StartMode, demo,
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

/// Steps the model's run `events` times, checking every object after each, and gives each state
/// seen, so a test knows what it covered.
fn agrees_at_every_event(model: &ModelDescription, events: usize) -> Vec<(ProcessState, bool)> {
    let mut seen = Vec::new();
    let mut run = model.build(7);
    run.init().unwrap();
    for _ in 0..events {
        run.step().unwrap();
        let now = run.time();
        for id in 0..run.state().objects.len() as u32 {
            let object = run.object(id).unwrap();
            let report = object.report(now);
            let glance = object.glance();
            assert_eq!(glance.held, report.contents.len(), "object {id} at {now:?}");
            assert_eq!(glance.process, report.process, "object {id} at {now:?}");
            assert_eq!(
                glance.interrupted, report.interrupted,
                "object {id} at {now:?}"
            );
            let held: Vec<(u32, u16)> = (0..)
                .map_while(|at| object.held_mu(at))
                .map(|mu| (mu.id, mu.kind()))
                .collect();
            let reported: Vec<(u32, u16)> = report
                .contents
                .iter()
                .copied()
                .zip(report.content_kinds.iter().copied())
                .collect();
            assert_eq!(held, reported, "object {id} at {now:?}");
            assert_eq!(
                object.statistics_now(now),
                report.statistics,
                "object {id} at {now:?}"
            );
            let state = (glance.process, glance.interrupted.is_some());
            if !seen.contains(&state) {
                seen.push(state);
            }
        }
    }
    seen
}

#[test]
fn the_demo_with_failures_buffers_and_drains() {
    let seen = agrees_at_every_event(&demo::model(), 3_000);
    assert!(
        seen.iter().any(|&(_, interrupted)| interrupted),
        "a failure is covered"
    );
    agrees_at_every_event(&demo::buffered_line(), 3_000);
}

#[test]
fn conveyors_and_cross_conveyors() {
    agrees_at_every_event(&demo::conveyor_line(), 3_000);
    agrees_at_every_event(&demo::cross_line(), 3_000);
}

#[test]
fn stations_with_a_capacity() {
    let mut model = demo::model();
    for id in 0..model.object_count() {
        if model.kind(id) == crabsim::ObjectKind::Station {
            model.set_station_capacity(
                id,
                3,
                if id % 2 == 0 {
                    StartMode::Batch
                } else {
                    StartMode::Individual
                },
            );
        }
    }
    agrees_at_every_event(&model, 3_000);
}

#[test]
fn an_assembly_station_loading_its_parts() {
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(
        MuKind {
            length: 1.2,
            width: 0.8,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    model.set_capacity(frame, 2);
    let frames = model.add_source(secs(20));
    model.set_mu_kind(frames, frame);
    let parts = model.add_source(secs(3));
    let failures = FailureProfile::new(
        0.9,
        Distribution::ERLANG {
            mean: 30_000.0,
            k: 2,
        },
        0,
    );
    let assembly = model.add_assembly_station(
        secs(5),
        failures,
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry {
                select: Select::From(parts),
                count: PartCount::Fixed(2),
                matching: None,
                process_time: None,
            }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    model.set_handling_times(assembly, secs(2), secs(1));
    let out = model.add_drain();
    model.connect(frames, assembly);
    model.connect(parts, assembly);
    model.connect(assembly, out);
    let seen = agrees_at_every_event(&model, 3_000);
    for state in [
        ProcessState::Loading,
        ProcessState::Unloading,
        ProcessState::WaitingForParts,
    ] {
        assert!(
            seen.iter().any(|(seen, _)| *seen == state),
            "{state:?} is covered"
        );
    }
}
