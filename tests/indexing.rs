//! An Indexing table (ADR 0034, spec issue 256, PR 2), tested at the run's interface: Init,
//! advance, Reset, then read occurrences and state.

use crabsim::random_numbers::Distribution;
use crabsim::{EventType, FailureProfile, Indexing, ModelDescription, ObjectState, Occurrence, OccurrenceKind, Picture, ProcessState, Recording, RunState, SessionOutput, SimTime, SimulationRun};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn never_fails() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn object(state: &RunState, id: u32) -> &ObjectState {
    &state.objects[id as usize]
}

fn run_to(model: &ModelDescription, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// When each MU moved from `from` to `to`, in seconds.
fn moved(occurrences: &[Occurrence], from: u32, to: u32) -> Vec<u64> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuMoved { from: f, to: t, .. } if f == from && t == to => Some(o.time.as_secs()),
            _ => None,
        })
        .collect()
}

/// A Source with an MU every `interval` seconds, a table of four places, loaded at the first and
/// unloaded at the last, the second working 10 s and the third 5 s, indexing in 2 s, and a Drain.
fn line(interval: u64) -> (ModelDescription, u32, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(interval));
    let table = model.add_indexing_table(Indexing::new(vec![secs(0), secs(10), secs(5), secs(0)], 0, 3, secs(2)), never_fails());
    let out = model.add_drain();
    model.connect(source, table);
    model.connect(table, out);
    (model, table, out)
}

#[test]
fn a_full_table_passes_on_one_mu_each_cycle_its_longest_place_and_its_index_time() {
    let (model, table, out) = line(1);
    let (run, occurrences) = run_to(&model, 100);
    // Indexing at 1 s, 13 s and 25 s: the first MU reaches the last place at 27 s. Every 12 s
    // after, the 10 s place and 2 s of indexing, another follows.
    assert_eq!(&moved(&occurrences, table, out)[..4], &[27, 39, 51, 63]);
    // A new MU is loaded as soon as the table has indexed, the load place being empty.
    assert_eq!(&moved(&occurrences, 0, table)[..4], &[1, 3, 15, 27]);
    let indexing: Vec<u64> = occurrences
        .iter()
        .filter_map(|o| matches!(o.kind, OccurrenceKind::Indexing { object_id, .. } if object_id == table).then_some(o.time.as_secs()))
        .collect();
    assert_eq!(&indexing[..4], &[1, 13, 25, 37]);
    let state = run.state();
    let places = object(&state, table).table.as_ref().expect("a table reports its places");
    assert_eq!(places.places.len(), 4);
    assert_eq!((places.load_place, places.unload_place), (0, 3));
    assert_eq!(places.places.iter().filter(|place| place.is_some()).count(), object(&state, table).contents.len());
}

#[test]
fn a_gap_goes_round_when_no_mu_comes_and_an_empty_table_waits() {
    let (model, table, out) = line(30);
    let (run, occurrences) = run_to(&model, 59);
    // The MU arriving at 30 s goes round alone: three indexes and its places' 15 s.
    assert_eq!(moved(&occurrences, table, out), vec![51]);
    let indexes = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Indexed { .. })).count();
    assert_eq!(indexes, 3, "empty after 51 s, it waits for the next MU");
    assert_eq!(object(&run.state(), table).process, ProcessState::Idle);
}

#[test]
fn a_stop_freezes_indexing_and_the_work_on_every_place() {
    let (model, table, out) = line(1);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    // Indexing from 13 s to 15 s, stopped from 14 s to 19 s: it is done at 20 s, and every MU
    // leaves 5 s later than without the stop.
    run.schedule_event(secs(14), EventType::StopOn, table).unwrap();
    run.schedule_event(secs(19), EventType::StopOff, table).unwrap();
    occurrences.extend(run.advance_to(secs(70)).unwrap());
    assert_eq!(&moved(&occurrences, table, out)[..3], &[32, 44, 56]);
}

#[test]
fn reset_empties_the_table() {
    let (model, table, _) = line(1);
    let (mut run, _) = run_to(&model, 30);
    run.reset();
    let _ = run.init().unwrap();
    let state = run.state();
    assert!(object(&state, table).contents.is_empty());
    assert!(object(&state, table).table.as_ref().unwrap().places.iter().all(Option::is_none));
    let (fresh, _) = run_to(&model, 0);
    assert_eq!(state, fresh.state());
}

#[test]
fn the_picture_follows_the_table_as_the_run_does() {
    let (model, table, _) = line(1);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut picture = Picture::new();
    let _ = run.init().unwrap();
    picture.observe(&SessionOutput::State(run.state()));
    for step in 1..=400u64 {
        let now = SimTime::from_millis(step * 250);
        let occurrences = run.advance_to(now).unwrap();
        picture.observe(&SessionOutput::Occurrences(occurrences));
        picture.observe(&SessionOutput::ShownTime(now));
        let state = run.state();
        let shown = picture.object(table).unwrap();
        assert_eq!(shown.process(), object(&state, table).process, "at {now:?}");
        // Its cycles are statistics, which only a full state brings.
        let without_figures = |table: &crabsim::TableState| crabsim::TableState { figures: crabsim::TableFigures::default(), ..table.clone() };
        assert_eq!(shown.table().map(without_figures), object(&state, table).table.as_deref().map(without_figures), "at {now:?}");
    }
}

#[test]
fn a_table_is_reported_as_a_station_with_a_place_each() {
    let (model, table, _) = line(1);
    let (run, _) = run_to(&model, 0);
    assert_eq!(object(&run.state(), table).kind, crabsim::ObjectKind::Station);
    assert_eq!(model.kind(table), crabsim::ObjectKind::Station);
}

#[test]
fn a_table_whose_unloaded_mu_cant_leave_waits_blocked_before_indexing_again() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let table = model.add_indexing_table(Indexing::new(vec![secs(0), secs(10), secs(5), secs(0)], 0, 3, secs(2)), never_fails());
    let slow = model.add_station(secs(40), never_fails());
    let out = model.add_drain();
    model.connect(source, table);
    model.connect(table, slow);
    model.connect(slow, out);
    let (run, occurrences) = run_to(&model, 50);
    // The second MU reaches the last place at 39 s, while the slow Station works until 67 s; by
    // 49 s every other place's work is done.
    assert_eq!(object(&run.state(), table).process, ProcessState::Blocked);
    let (_, occurrences_later) = run_to(&model, 70);
    assert_eq!(moved(&occurrences_later, table, slow), vec![27, 67]);
    let indexing_after_39 = occurrences
        .iter()
        .filter(|o| o.time > secs(39) && matches!(o.kind, OccurrenceKind::Indexing { .. }))
        .count();
    assert_eq!(indexing_after_39, 0, "it doesn't index while its unload place is taken");
}

#[test]
fn a_tables_mean_cycle_and_dwell_are_counted_from_one_indexings_end_to_the_next() {
    use crabsim::figures::Figure;
    let (model, table, _) = line(1);
    let (mut run, _) = run_to(&model, 100);
    // Indexings end at 3 s, 15 s and every 12 s to 99 s: 8 cycles of 12 s, each standing 10 s.
    let state = run.state();
    let figures = object(&state, table).table.as_ref().unwrap().figures;
    assert_eq!((figures.cycles, figures.time_cycling, figures.time_dwelling), (8, secs(96), secs(80)));
    assert_eq!(Figure::MeanCycleTime.value(object(&state, table)), Some(12.0));
    assert_eq!(Figure::MeanDwellTime.value(object(&state, table)), Some(10.0));
    // Over the stretch from 50 s: the cycles ending at 63, 75, 87 and 99 s.
    let (earlier_run, _) = run_to(&model, 50);
    let earlier = earlier_run.state();
    assert_eq!(Figure::MeanCycleTime.value_over(object(&earlier, table), object(&state, table)), Some(12.0));
    // A Station that isn't a table has neither.
    let mut plain = ModelDescription::new();
    let source = plain.add_source(secs(1));
    let station = plain.add_station(secs(1), never_fails());
    let drain = plain.add_drain();
    plain.connect(source, station);
    plain.connect(station, drain);
    let (plain_run, _) = run_to(&plain, 10);
    assert_eq!(Figure::MeanCycleTime.value(object(&plain_run.state(), station)), None);
    // Clearing statistics counts afresh from the next indexing's end, 111 s.
    run.clear_statistics();
    run.advance_to(secs(124)).unwrap();
    let figures = object(&run.state(), table).table.as_ref().unwrap().figures;
    assert_eq!((figures.cycles, figures.time_cycling), (1, secs(12)));
    // Reset forgets them.
    run.reset();
    run.init().unwrap();
    assert_eq!(object(&run.state(), table).table.as_ref().unwrap().figures, crabsim::TableFigures::default());
}
