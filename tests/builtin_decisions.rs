//! The decision record of the built-in strategies (ADR 0030 amended 2026-12-08, spec issue 253):
//! round robin, weighted, by destination and a cross conveyor's choice of exit, each with the
//! successors in the order offered, every refusal with its reason and where the MU went; recorded
//! only while a run keeps the decision record, and changing nothing.

use crabsim::attributes::AttributeId;
use crabsim::distribution::{DistributionRule, Order, Rank, WeighBy, WeightedRule};
use crabsim::random_numbers::Distribution;
use crabsim::routing::PlanStep;
use crabsim::figures::Figure;
use crabsim::rules::{Action, RuleLine, RuleScope, Rules};
use crabsim::{
    Answer, Assembly, Builtin, BuiltinAnswer, DecidedBy, FailureProfile, Listed, ModelDescription, MuKind, Occurrence, OccurrenceKind, OccurrenceType, PartCount, PartEntry, PartsTime, RecordedDecision, Recording,
    Refused, Select, Side, SimTime, SimulationRun, Start,
};

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

fn run(model: &ModelDescription, recording: Recording, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(recording);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// Every built-in decision at `object`, with when and where its MU went.
fn builtin_at(model: &ModelDescription, object: u32, until: u64) -> Vec<(SimTime, RecordedDecision, BuiltinAnswer, Option<u32>)> {
    let (mut ran, occurrences) = run(model, Recording::ALL.with(OccurrenceType::Decided), until);
    let taken = ran.take_decisions();
    crabsim::decisions::made(&occurrences, &taken)
        .into_iter()
        .filter(|made| made.decision.object == object && made.decision.by == DecidedBy::Builtin)
        .map(|made| {
            let Answer::Builtin(answer) = &made.decision.answer else { panic!("a built-in decision answers as one") };
            let answer = (**answer).clone();
            (made.time, made.decision, answer, made.went_to)
        })
        .collect()
}

/// A Source every 10 s into a Split working no time, then A (25 s) and B (1 s), one Drain.
struct Split {
    model: ModelDescription,
    split: u32,
    a: u32,
    b: u32,
}

fn split() -> Split {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let split = model.add_station(SimTime::ZERO, never());
    let a = model.add_station(secs(25), never());
    let b = model.add_station(secs(1), never());
    let drain = model.add_drain();
    model.connect(source, split);
    model.connect(split, a);
    model.connect(split, b);
    model.connect(a, drain);
    model.connect(b, drain);
    Split { model, split, a, b }
}

#[test]
fn round_robin_records_the_order_offered_each_refusal_and_where_the_mu_went() {
    let s = split();

    let decided = builtin_at(&s.model, s.split, 35);

    // 10 s: to A. 20 s: B's turn, B takes it. 30 s: A's turn, but A works on its MU till 35 s.
    let answers: Vec<(SimTime, Vec<u32>, Vec<(u32, Refused)>, Option<u32>)> = decided.iter().map(|(at, _, answer, went)| (*at, answer.offered.clone(), answer.refused.clone(), *went)).collect();
    assert_eq!(
        answers,
        [
            (secs(10), vec![s.a], vec![], Some(s.a)),
            (secs(20), vec![s.b], vec![], Some(s.b)),
            (secs(30), vec![s.a, s.b], vec![(s.a, Refused::Full)], Some(s.b)),
        ]
    );
    assert!(decided.iter().all(|(_, _, answer, _)| answer.strategy == Builtin::RoundRobin && answer.listed.is_none() && !answer.retry));
    assert_eq!(decided[0].1.mu, 1);
}

#[test]
fn a_waiting_mu_answering_a_retry_is_recorded_with_its_retry_and_an_interrupted_successor_refuses_as_such() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let only = model.add_station(secs(15), never());
    let drain = model.add_drain();
    model.connect(source, only);
    model.connect(only, drain);
    let mut ran = model.build(0);
    ran.set_recording(Recording::ALL.with(OccurrenceType::Decided));
    let mut occurrences = ran.init().unwrap();
    ran.schedule_event(secs(30), crabsim::EventType::PauseOn, only).unwrap();
    ran.schedule_event(secs(45), crabsim::EventType::PauseOff, only).unwrap();
    occurrences.extend(ran.advance_to(secs(60)).unwrap());
    let taken = ran.take_decisions();
    let at_source: Vec<BuiltinAnswer> = crabsim::decisions::made(&occurrences, &taken)
        .into_iter()
        .filter(|made| made.decision.object == source)
        .map(|made| match made.decision.answer {
            Answer::Builtin(answer) => *answer,
            other => panic!("{other:?}"),
        })
        .collect();

    // The Source's second MU, at 20 s, finds the Station busy till 25 s; its fourth, at 40 s,
    // finds it paused, empty, from 30 s to 45 s.
    assert!(at_source.iter().any(|answer| answer.refused == [(only, Refused::Full)]), "{at_source:#?}");
    assert!(at_source.iter().any(|answer| answer.refused == [(only, Refused::Interrupted)]), "{at_source:#?}");
    assert!(at_source.iter().any(|answer| answer.retry && answer.refused.is_empty()), "the Station's retry, answered: {at_source:#?}");
}

#[test]
fn weighted_records_its_ranking_as_the_order_offered() {
    let mut s = split();
    // Smallest process time onward first: B, then A.
    s.model.set_distribution(s.split, DistributionRule::Weighted(WeightedRule { by: WeighBy::ProcessTime, order: Order::Smallest, rank: Rank::Successor, drains: None }));

    let decided = builtin_at(&s.model, s.split, 10);

    assert_eq!(decided.len(), 1);
    let (_, _, answer, went) = &decided[0];
    assert_eq!(answer.strategy, Builtin::Weighted);
    assert_eq!(answer.offered, [s.b]);
    assert_eq!(*went, Some(s.b));
}

#[test]
fn by_destination_offers_only_the_successors_reaching_the_mus_next_destination() {
    let mut s = split();
    let to_a = s.model.add_destination(&[s.a]);
    let kind = s.model.add_mu_kind_with_plan(MuKind::default(), vec![PlanStep { at: to_a, process_time: None }]);
    s.model.set_mu_kind(0, kind);
    s.model.set_distribution(s.split, DistributionRule::ByDestination(Box::new(DistributionRule::RoundRobin)));

    let decided = builtin_at(&s.model, s.split, 20);

    let (_, decision, answer, went) = &decided[1];
    assert_eq!(answer.strategy, Builtin::ByDestination { weighted: false });
    assert_eq!(answer.offered, [s.a], "B doesn't reach A");
    assert_eq!(answer.refused, [(s.a, Refused::Full)], "A works on the first MU till 35 s");
    assert_eq!(*went, None, "it waits");
    assert_eq!(decision.step, to_a);
}

#[test]
fn a_cross_conveyor_records_the_exits_listing_the_destination_or_that_it_went_straight_across() {
    let build = |to_spur: bool| {
        let mut model = ModelDescription::new();
        let source = model.add_source(secs(10));
        let cross = model.add_cross_conveyor(0.6, 0.6, 0.5);
        let ahead = model.add_drain();
        let spur = model.add_drain();
        model.connect_at(source, None, cross, Some(Side::Back));
        model.connect_at(cross, Some(Side::Front), ahead, None);
        model.connect_at(cross, Some(Side::Left), spur, None);
        let to = model.add_destination(&[spur]);
        model.set_exit_destinations(cross, Side::Left, &[to]);
        if to_spur {
            let kind = model.add_mu_kind_with_plan(MuKind::default(), vec![PlanStep { at: to, process_time: None }]);
            model.set_mu_kind(source, kind);
        }
        (model, cross, ahead, spur)
    };

    let (model, cross, ahead, _) = build(false);
    let decided = builtin_at(&model, cross, 15);
    assert_eq!(decided[0].2.listed, Some(Listed::StraightAcross));
    assert_eq!(decided[0].2.offered, [ahead]);
    assert_eq!(decided[0].3, Some(ahead));

    let (model, cross, _, spur) = build(true);
    let decided = builtin_at(&model, cross, 15);
    assert_eq!(decided[0].2.listed, Some(Listed::Exits(vec![spur])));
    assert_eq!(decided[0].2.offered, [spur]);
    assert_eq!(decided[0].3, Some(spur));
}

/// Parts of order `part` every 10 s into a cross conveyor, which sends each by either side: on its
/// left to an Assembly station whose frames are of order 1, matching parts by it, on its right to
/// a Drain. Gives the cross conveyor, the station and the Drain.
fn to_a_matching_station_or_past_it(part: f64) -> (ModelDescription, u32, u32, u32) {
    const ORDER: AttributeId = 0;
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 1);
    model.declare_attribute(frame, ORDER, 1.0);
    let frames = model.add_source(secs(1));
    model.set_mu_kind(frames, frame);
    let parts = model.add_source(secs(10));
    let cross = model.add_cross_conveyor(0.6, 0.6, 0.5);
    let entry = PartEntry { select: Select::From(cross), count: PartCount::Fixed(1), matching: Some(ORDER), process_time: None };
    let assembly = Assembly { main: Select::Kinds(vec![frame]), parts: vec![entry], start: Start::AllParts, time: PartsTime::Station };
    let station = model.add_assembly_station(secs(1), never(), assembly);
    let past = model.add_drain();
    let out = model.add_drain();
    model.connect(frames, station);
    model.connect(station, out);
    model.connect_at(parts, None, cross, Some(Side::Back));
    model.connect_at(cross, Some(Side::Left), station, None);
    model.connect_at(cross, Some(Side::Right), past, None);
    let either = model.add_destination(&[station, past]);
    model.set_exit_destinations(cross, Side::Left, &[either]);
    model.set_exit_destinations(cross, Side::Right, &[either]);
    let kind = model.add_separate_mu_kind(MuKind::default(), vec![PlanStep { at: either, process_time: None }]);
    model.declare_attribute(kind, ORDER, part);
    model.set_mu_kind(parts, kind);
    (model, cross, station, past)
}

/// How many MUs moved out of `from` into `to`.
fn moved(occurrences: &[Occurrence], from: u32, to: u32) -> usize {
    occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::MuMoved { from: f, to: t, .. } if (f, t) == (from, to))).count()
}

#[test]
fn a_cross_conveyor_sends_a_part_to_a_station_it_matches_and_past_one_it_doesnt_as_it_records() {
    // By turns, as the station waits for a part again by the time the next one comes.
    let (model, cross, station, past) = to_a_matching_station_or_past_it(1.0);
    let (_, occurrences) = run(&model, Recording::ALL, 205);
    assert_eq!((moved(&occurrences, cross, station), moved(&occurrences, cross, past)), (10, 10));
    let decided = builtin_at(&model, cross, 205);
    assert_eq!(decided.len(), 20);
    for (_, _, answer, went_to) in decided {
        assert_eq!(answer.offered.last().copied(), went_to, "it went where the record says it was taken");
    }

    let (model, cross, station, past) = to_a_matching_station_or_past_it(2.0);
    let (_, occurrences) = run(&model, Recording::ALL, 205);
    assert_eq!((moved(&occurrences, cross, station), moved(&occurrences, cross, past)), (0, 20), "a part of another order");
    assert!(builtin_at(&model, cross, 205).iter().all(|(_, _, _, went_to)| *went_to == Some(past)));
}

#[test]
fn a_cross_conveyors_rules_know_whether_a_station_matches_its_parts_too() {
    // The one holding most first, which is the station with its frame, never the Drain.
    let fullest = Action::Best { figure: Figure::Mus, scope: RuleScope::Now, largest: true, among: vec![0, 1], wait: false };
    for (part, then, expected) in [
        (1.0, fullest.clone(), (20, 0)),
        (2.0, fullest, (0, 20)),
        (1.0, Action::RoundRobin { among: vec![0, 1] }, (10, 10)),
        (2.0, Action::RoundRobin { among: vec![0, 1] }, (0, 20)),
    ] {
        let (mut model, cross, station, past) = to_a_matching_station_or_past_it(part);
        model.set_rules(cross, Rules { lines: vec![RuleLine { when: Vec::new(), then: then.clone() }] });
        let (_, occurrences) = run(&model, Recording::ALL, 205);
        assert_eq!((moved(&occurrences, cross, station), moved(&occurrences, cross, past)), expected, "order {part}, {then:?}");
    }
}

#[test]
fn nothing_is_recorded_without_the_decision_record_and_keeping_it_changes_no_result() {
    let model = crabsim::demo::model();
    let (mut plain, plain_occurrences) = run(&model, Recording::ALL, 4 * 3600);
    assert!(plain.take_decisions().is_empty());
    let (mut recorded, recorded_occurrences) = run(&model, Recording::ALL.with(OccurrenceType::Decided), 4 * 3600);
    assert!(!recorded.take_decisions().is_empty());
    let without: Vec<&Occurrence> = recorded_occurrences.iter().filter(|o| !matches!(o.kind, OccurrenceKind::Decided { .. })).collect();
    assert_eq!(without, plain_occurrences.iter().collect::<Vec<_>>());
    assert_eq!(format!("{:?}", recorded.state()), format!("{:?}", plain.state()));
}
