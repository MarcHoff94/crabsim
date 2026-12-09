//! The decision record of the built-in strategies (ADR 0030 amended 2026-12-08, spec issue 253):
//! round robin, weighted, by destination and a cross conveyor's choice of exit, each with the
//! successors in the order offered, every refusal with its reason and where the MU went; recorded
//! only while a run keeps the decision record, and changing nothing.

use crabsim::distribution::{DistributionRule, Order, Rank, WeighBy, WeightedRule};
use crabsim::random_numbers::Distribution;
use crabsim::routing::PlanStep;
use crabsim::{
    Answer, Builtin, BuiltinAnswer, DecidedBy, FailureProfile, Listed, ModelDescription, MuKind, Occurrence, OccurrenceKind, OccurrenceType, RecordedDecision, Recording, Refused, Side,
    SimTime, SimulationRun,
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
