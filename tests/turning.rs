//! Cross conveyors that turn MUs (ADR 0034, spec issue 256, PR 3), tested at the run's seam with
//! times worked out by hand. A cross conveyor is 0.6 by 0.6 m at 0.5 m/s with a switch time of
//! 2 s, and its MUs the built-in MU, 0.6 m long, 0.4 m wide and booked at its centre.

use crabsim::routing::PlanStep;
use crabsim::{ModelDescription, MuKind, Occurrence, OccurrenceKind, Recording, RunState, Side, SimTime, SimulationRun};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn millis(ms: u64) -> SimTime {
    SimTime::from_millis(ms)
}

fn run_until(model: &ModelDescription, until: SimTime) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(until).unwrap());
    (run, occurrences)
}

fn moves(occurrences: &[Occurrence], from: u32, to: u32) -> Vec<SimTime> {
    occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::MuMoved { from: f, to: t, .. } if f == from && t == to)).map(|o| o.time).collect()
}

fn object(state: &RunState, id: u32) -> &crabsim::ObjectState {
    &state.objects[id as usize]
}

/// A Source every 100 s onto a 10 m feed into a cross conveyor's back, which sends its MUs out by
/// `exit` onto a 10 m outfeed to a Drain, `turns` naming the sides that turn MUs, in 2 s.
fn line(exit: Side, turns: &[Side]) -> (ModelDescription, u32, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(100));
    let feed = model.add_conveyor(10.0, 0.6, 0.5);
    let cross = model.add_cross_conveyor(0.6, 0.6, 0.5);
    let out = model.add_conveyor(10.0, 0.6, 0.5);
    let drain = model.add_drain();
    model.connect(source, feed);
    model.connect_at(feed, None, cross, Some(Side::Back));
    model.connect_at(cross, Some(exit), out, None);
    model.connect(out, drain);
    let to = model.add_destination(&[drain]);
    model.set_exit_destinations(cross, exit, &[to]);
    let kind = model.add_mu_kind_with_plan(MuKind::default(), vec![PlanStep { at: to, process_time: None }]);
    model.set_mu_kind(source, kind);
    model.set_turns(cross, turns, secs(2));
    (model, cross, out)
}

#[test]
fn a_side_that_turns_has_an_mu_turned_after_the_switch_so_it_leaves_lengthwise() {
    let (model, cross, out) = line(Side::Left, &[Side::Left]);
    let (run, occurrences) = run_until(&model, secs(130));
    // At the centre at 120.6 s, switching 2 s and turning 2 s, then leaving lengthwise: its front
    // 0.6 m in, at the side already, and its booking point 0.3 m behind it, 0.6 s later.
    assert_eq!(moves(&occurrences, cross, out), [millis(125_200)]);
    let position = object(&run.state(), out).positions[0];
    assert!(!position.crosswise, "{position:?}");
    assert!((position.front - (0.3 + 4.8 * 0.5)).abs() < 1e-9, "{position:?}");
    let figures = object(&run.state(), cross).cross.as_deref().copied().unwrap();
    assert_eq!(figures.time_switching, secs(4), "switching and turning, both standing at the centre");
}

#[test]
fn without_turning_the_same_mu_leaves_crosswise_after_the_switch_alone() {
    let (model, cross, out) = line(Side::Left, &[]);
    let (run, occurrences) = run_until(&model, secs(130));
    assert_eq!(moves(&occurrences, cross, out), [millis(123_200)]);
    assert!(object(&run.state(), out).positions[0].crosswise);
}

#[test]
fn an_mu_that_would_leave_lengthwise_anyway_passes_a_turning_side_without_stopping() {
    let (model, cross, out) = line(Side::Front, &[Side::Front]);
    let (run, occurrences) = run_until(&model, secs(130));
    assert_eq!(moves(&occurrences, cross, out), [millis(121_200)], "straight through, as without turning");
    assert!(!object(&run.state(), out).positions[0].crosswise);
    let standing = occurrences.iter().any(|o| matches!(o.kind, OccurrenceKind::MotionPlanned { at, speed, .. } if at == cross && speed == 0.0));
    assert!(!standing, "it never stops");
}

#[test]
fn an_mu_coming_in_crosswise_is_turned_at_the_centre_of_a_turntable_going_straight_across() {
    // A first cross conveyor sends the MU out sideways, crosswise, into the back of a second, a
    // turntable whose front turns it, so it leaves lengthwise.
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(100));
    let first = model.add_cross_conveyor(0.6, 0.6, 0.5);
    let table = model.add_cross_conveyor(0.6, 0.6, 0.5);
    let out = model.add_conveyor(10.0, 0.6, 0.5);
    let drain = model.add_drain();
    model.connect_at(source, None, first, Some(Side::Back));
    model.connect_at(first, Some(Side::Left), table, Some(Side::Back));
    model.connect_at(table, Some(Side::Front), out, None);
    model.connect(out, drain);
    let to = model.add_destination(&[drain]);
    model.set_exit_destinations(first, Side::Left, &[to]);
    let kind = model.add_mu_kind_with_plan(MuKind::default(), vec![PlanStep { at: to, process_time: None }]);
    model.set_mu_kind(source, kind);
    model.set_turns(table, &[Side::Front], secs(3));
    let (run, occurrences) = run_until(&model, secs(112));
    let stood: Vec<(SimTime, bool)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MotionPlanned { at, speed, crosswise, .. } if at == table => Some((o.time, speed == 0.0 && crosswise)),
            _ => None,
        })
        .collect();
    assert!(stood.iter().any(|&(_, standing_crosswise)| standing_crosswise), "it stands at the centre crosswise to be turned: {stood:?}");
    assert_eq!(moves(&occurrences, table, out).len(), 1);
    assert!(!object(&run.state(), out).positions[0].crosswise, "turned, it leaves lengthwise");
}

#[test]
fn reset_forgets_a_turn_and_replays_the_same() {
    let (model, _, _) = line(Side::Left, &[Side::Left]);
    let (mut run, first) = run_until(&model, millis(122_000));
    run.reset();
    let mut again = run.init().unwrap();
    again.extend(run.advance_to(millis(122_000)).unwrap());
    assert_eq!(first, again);
}

/// Watching that each MU enters the outfeed lengthwise (`Out.entering_mu.orientation =
/// lengthwise`): broken without turning, met with it, and an MU from an object without geometry
/// always lengthwise.
#[test]
fn a_watch_on_orientation_sees_how_each_mu_lies_as_it_enters() {
    use crabsim::watch::{Watch, Watched};
    let lengthwise = |out: u32| vec![Watch { object: out, watched: Watched::Crosswise, inside: false }];
    for (turns, breaks) in [(&[][..], 1), (&[Side::Left][..], 0)] {
        let (model, _, out) = line(Side::Left, turns);
        let mut run = model.build(0);
        run.watch(lengthwise(out));
        run.init().unwrap();
        run.advance_to(secs(130)).unwrap();
        let state = run.state();
        assert_eq!(state.watches[0].breaks, breaks, "turning at {turns:?}");
        if breaks == 1 {
            assert_eq!(state.watches[0].first.as_ref().unwrap().time, millis(123_200));
        }
    }
    // A Drain after a conveyor fed from a Source: every MU lengthwise, and a crosswise watch broken.
    let (model, _, out) = line(Side::Front, &[]);
    let drain = out + 1;
    let mut run = model.build(0);
    run.watch(vec![Watch { object: drain, watched: Watched::Crosswise, inside: true }]);
    run.init().unwrap();
    run.advance_to(secs(200)).unwrap();
    assert_eq!(run.state().watches[0].breaks, 1, "lengthwise into the Drain, which a crosswise watch breaks");
}
