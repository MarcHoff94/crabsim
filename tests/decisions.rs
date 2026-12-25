//! The decision record (ADR 0030, spec issue 162's PR 6) at the run's interface: a run asked for
//! it records, for each decision by rules, a Station's process-time lines or user code, the MU,
//! what the decision read with the values it found and its answer; nothing is recorded unless it
//! is asked for by name, and recording it changes no result.

use std::sync::{Arc, Mutex};

use crabsim::figures::Figure;
use crabsim::random_numbers::Distribution;
use crabsim::routing::PlanStep;
use crabsim::rules::{Action, Compare, Condition, Operand, Reading, RuleLine, RuleScope, Rules, TimeLine, TimeRules};
use crabsim::{
    Answer, DecidedBy, Decision, FailureProfile, HookCall, HookError, HookRun, Hooks, ModelDescription, MuKind, ObjectHooks, Occurrence, OccurrenceKind, OccurrenceType, Read,
    Readout, RecordedDecision, Recording, SimTime, SimulationRun,
};

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

/// Every occurrence and the decision record.
fn everything() -> Recording {
    Recording::ALL.with(OccurrenceType::Decided)
}

fn run(model: &ModelDescription, recording: Recording, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(recording);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// The decisions the run recorded, each with its time: its `Decided` occurrences paired in order
/// with the decisions it keeps beside them.
fn decisions(occurrences: &[Occurrence], run: &mut SimulationRun) -> Vec<(SimTime, RecordedDecision)> {
    let taken = run.take_decisions();
    let markers = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Decided { .. })).count();
    assert_eq!(markers, taken.len(), "one decision for each `Decided` occurrence");
    crabsim::decisions::made(occurrences, &taken).into_iter().map(|made| (made.time, made.decision)).filter(|(_, decision)| decision.by != DecidedBy::Builtin).collect()
}

/// Where the MU went from `from` next after `since`: the object it moved into.
fn went_to(occurrences: &[Occurrence], mu: u32, from: u32, since: SimTime) -> Option<u32> {
    occurrences.iter().filter(|o| o.time >= since).find_map(|o| match o.kind {
        OccurrenceKind::MuMoved { mu_id, from: moved_from, to } if mu_id == mu && moved_from == from => Some(to),
        _ => None,
    })
}

fn figure(line: usize, object: u32, figure: Figure, scope: RuleScope, value: f64) -> Read {
    Read { line: Some(line), what: Readout::Figure { object, figure, scope, value: Some(value) } }
}

/// A Source every 10 s, a Split working no time, A working 25 s and B 1 s, one Drain.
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

/// Sends an MU to B while A holds one, otherwise to A.
fn to_b_while_a_is_busy(s: &mut Split) {
    let a_busy = Condition::Compare { left: Reading { object: s.a, figure: Figure::Mus, scope: RuleScope::Now }, compare: Compare::AtLeast, right: Operand::Number(1.0) };
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: vec![vec![a_busy]], then: Action::To(1) }, RuleLine { when: Vec::new(), then: Action::To(0) }] });
}

#[test]
fn nothing_is_recorded_unless_the_decision_record_is_asked_for_by_name() {
    let mut s = split();
    to_b_while_a_is_busy(&mut s);
    let (_, occurrences) = run(&s.model, Recording::NOTHING, 100);
    assert!(occurrences.is_empty());
    let (mut ran, occurrences) = run(&s.model, Recording::ALL, 100);
    assert!(!occurrences.is_empty());
    assert!(decisions(&occurrences, &mut ran).is_empty(), "recording everything else leaves the decision record out");
    let (mut ran, occurrences) = run(&s.model, Recording::only(&[OccurrenceType::Decided]), 100);
    assert!(occurrences.iter().all(|o| matches!(o.kind, OccurrenceKind::Decided { .. })));
    assert_eq!(decisions(&occurrences, &mut ran).len(), 10, "one decision for each MU passed on by 100 s, at 10 s, 20 s and so on to 100 s");
}

#[test]
fn a_rule_records_what_each_line_read_and_its_answer() {
    let mut s = split();
    to_b_while_a_is_busy(&mut s);
    let (mut ran, occurrences) = run(&s.model, everything(), 25);
    let decided = decisions(&occurrences, &mut ran);
    assert_eq!(decided.len(), 2, "{decided:?}");

    // The first MU finds A empty: the first line reads A's MUs and doesn't hold, the second holds.
    let (time, first) = &decided[0];
    assert_eq!((first.object, first.by, first.line), (s.split, DecidedBy::Rules, Some(1)));
    assert_eq!(first.read, vec![figure(0, s.a, Figure::Mus, RuleScope::Now, 0.0)]);
    assert_eq!(first.answer, Answer::Offered(vec![s.a]));
    assert_eq!(first.kind, 0, "the built-in MU");
    assert_eq!(first.step, crabsim::NO_DESTINATION, "no work plan");
    assert_eq!(went_to(&occurrences, first.mu, s.split, *time), Some(s.a));

    // The second finds A working on the first: the first line holds.
    let (time, second) = &decided[1];
    assert_ne!(second.mu, first.mu);
    assert_eq!(second.line, Some(0));
    assert_eq!(second.read, vec![figure(0, s.a, Figure::Mus, RuleScope::Now, 1.0)]);
    assert_eq!(second.answer, Answer::Offered(vec![s.b]));
    assert_eq!(went_to(&occurrences, second.mu, s.split, *time), Some(s.b));
}

#[test]
fn the_best_by_a_figure_records_each_successors_value_and_the_order_offered() {
    let mut s = split();
    let smallest = Action::Best { figure: Figure::Mus, scope: RuleScope::Now, largest: false, among: Vec::new(), wait: false };
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: Vec::new(), then: smallest }] });
    let (mut ran, occurrences) = run(&s.model, everything(), 25);
    let decided = decisions(&occurrences, &mut ran);
    // Both empty, ties keep exit order; then A holds one.
    assert_eq!(decided[0].1.read, vec![figure(0, s.a, Figure::Mus, RuleScope::Now, 0.0), figure(0, s.b, Figure::Mus, RuleScope::Now, 0.0)]);
    assert_eq!(decided[0].1.answer, Answer::Offered(vec![s.a, s.b]));
    assert_eq!(decided[1].1.read, vec![figure(0, s.a, Figure::Mus, RuleScope::Now, 1.0), figure(0, s.b, Figure::Mus, RuleScope::Now, 0.0)]);
    assert_eq!(decided[1].1.answer, Answer::Offered(vec![s.b, s.a]));
}

#[test]
fn the_mus_class_the_time_of_day_round_robin_and_the_own_strategy_are_recorded() {
    let mut s = split();
    let frame = s.model.add_mu_kind(MuKind { length: 1.2, ..MuKind::default() });
    let never_true = Condition::TimeOfDay { compare: Compare::Below, time: SimTime::ZERO };
    let frames = Condition::Class { kinds: vec![frame], equal: true };
    s.model.set_rules(
        s.split,
        Rules {
            lines: vec![
                RuleLine { when: vec![vec![frames]], then: Action::To(0) },
                RuleLine { when: vec![vec![never_true]], then: Action::To(0) },
            ],
        },
    );
    let (mut ran, occurrences) = run(&s.model, everything(), 15);
    let (_, decided) = &decisions(&occurrences, &mut ran)[0];
    assert_eq!(decided.line, None, "no line held");
    assert_eq!(decided.read, vec![Read { line: Some(0), what: Readout::Class(0) }, Read { line: Some(1), what: Readout::TimeOfDay(secs(10)) }]);
    assert_eq!(decided.answer, Answer::OwnStrategy);

    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: Vec::new(), then: Action::RoundRobin { among: vec![1, 0] } }] });
    let (mut ran, occurrences) = run(&s.model, everything(), 15);
    let (_, decided) = &decisions(&occurrences, &mut ran)[0];
    assert_eq!((decided.line, &decided.answer), (Some(0), &Answer::RoundRobin(vec![s.a, s.b])), "among its successors, in exit order");
    assert!(decided.read.is_empty(), "a line without conditions reads nothing");
}

#[test]
fn a_waiting_mu_is_decided_again_each_time_it_tries_to_move_on() {
    // A Source every 10 s and a Station of 25 s behind a Split sending everything to it: from the
    // second MU on, the Split waits for it, and decides again on each retry.
    let mut s = split();
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: Vec::new(), then: Action::To(0) }] });
    let (mut ran, occurrences) = run(&s.model, everything(), 40);
    let decided = decisions(&occurrences, &mut ran);
    let second = decided[1].1.mu;
    let times: Vec<SimTime> = decided.iter().filter(|(_, decision)| decision.mu == second).map(|(time, _)| *time).collect();
    assert_eq!(times, vec![secs(20), secs(35)], "offered at 20 s, and again as A frees up at 35 s");
    assert_eq!(went_to(&occurrences, second, s.split, secs(20)), Some(s.a));
}

/// Two Sources into one Station of 20 s, plain MUs and frames, each every 100 s, then a Drain.
fn plain_and_frames(frame_plan: Option<SimTime>) -> (ModelDescription, u32, crabsim::MuKindId) {
    let mut model = ModelDescription::new();
    let plain = model.add_source(secs(100));
    let frames = model.add_source(secs(100));
    let station = model.add_station(secs(20), never());
    let drain = model.add_drain();
    let frame = match frame_plan {
        None => model.add_mu_kind(MuKind { length: 1.2, ..MuKind::default() }),
        Some(time) => {
            let at = model.add_destination(&[station]);
            model.add_mu_kind_with_plan(MuKind { length: 1.2, ..MuKind::default() }, vec![PlanStep { at, process_time: Some(time) }])
        }
    };
    model.set_mu_kind(frames, frame);
    model.connect(plain, station);
    model.connect(frames, station);
    model.connect(station, drain);
    let frames_30s = TimeLine { when: vec![vec![Condition::Class { kinds: vec![frame], equal: true }]], then: Some(secs(30).into()) };
    model.set_time_rules(station, TimeRules { lines: vec![frames_30s, TimeLine { when: Vec::new(), then: None }] });
    (model, station, frame)
}

#[test]
fn process_time_lines_record_the_time_they_give_and_a_plan_steps_own_time_winning() {
    let (model, station, frame) = plain_and_frames(None);
    let (mut ran, occurrences) = run(&model, everything(), 150);
    let decided = decisions(&occurrences, &mut ran);
    assert_eq!(decided.len(), 2, "{decided:?}");
    let by_kind = |kind| decided.iter().map(|(_, decision)| decision).find(|decision| decision.kind == kind).unwrap();
    let plain = by_kind(0);
    assert_eq!((plain.object, plain.by, plain.line), (station, DecidedBy::ProcessTime, Some(1)));
    assert_eq!(plain.read, vec![Read { line: Some(0), what: Readout::Class(0) }]);
    assert_eq!(plain.answer, Answer::OwnTime(secs(20)), "`default`: the Station's own time");
    let framed = by_kind(frame);
    assert_eq!(framed.line, Some(0));
    assert_eq!(framed.read, vec![Read { line: Some(0), what: Readout::Class(frame) }]);
    assert_eq!(framed.answer, Answer::Time(secs(30)));

    // On plan, its step's own time wins, and the record says so.
    let (model, _, frame) = plain_and_frames(Some(secs(50)));
    let (mut ran, occurrences) = run(&model, everything(), 150);
    let framed = decisions(&occurrences, &mut ran).into_iter().map(|(_, decision)| decision).find(|decision| decision.kind == frame).unwrap();
    assert_eq!((framed.line, &framed.answer), (Some(0), &Answer::PlanStep(secs(50))));
}

/// User code for a test: answers B for every MU, noting A's MUs as it reads them, and keeps
/// whether the run asked it to note what it reads.
#[derive(Clone)]
struct ToB {
    a: u32,
    b: u32,
    noting: Arc<Mutex<Vec<bool>>>,
}

impl Hooks for ToB {
    fn call(&mut self, _call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        self.noting.lock().unwrap().push(run.notes_reads());
        let held = run.state(self.a).map_or(0, |state| state.contents.len());
        run.note_read(Readout::Figure { object: self.a, figure: Figure::Mus, scope: RuleScope::Now, value: Some(held as f64) });
        Ok(Some(Decision::Successor(self.b)))
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

#[test]
fn a_distribution_hook_records_its_answer_and_what_its_code_read() {
    let s = split();
    let noting = Arc::new(Mutex::new(Vec::new()));
    let mut model = s.model.clone();
    model.set_hooks(Box::new(ToB { a: s.a, b: s.b, noting: noting.clone() }));
    model.set_object_hooks(s.split, ObjectHooks { distribution: Some(1), ..ObjectHooks::default() });

    let (mut ran, occurrences) = run(&model, Recording::ALL, 25);
    assert!(decisions(&occurrences, &mut ran).is_empty());
    assert!(noting.lock().unwrap().iter().all(|noted| !noted), "code is told nothing is noted");

    let (mut ran, occurrences) = run(&model, everything(), 25);
    let (time, decided) = &decisions(&occurrences, &mut ran)[0];
    assert_eq!((decided.object, decided.by, decided.line), (s.split, DecidedBy::Code, None));
    assert_eq!(decided.read, vec![Read { line: None, what: Readout::Figure { object: s.a, figure: Figure::Mus, scope: RuleScope::Now, value: Some(0.0) } }]);
    assert_eq!(decided.answer, Answer::Successor(s.b));
    assert_eq!(went_to(&occurrences, decided.mu, s.split, *time), Some(s.b));
    assert!(noting.lock().unwrap().iter().any(|&noted| noted));
}

#[test]
fn a_conveyor_and_a_cross_conveyor_record_their_rules_decisions() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let belt = model.add_conveyor(4.0, 0.6, 0.5);
    let a = model.add_station(secs(1), never());
    let b = model.add_station(secs(1), never());
    let drain = model.add_drain();
    model.connect(source, belt);
    model.connect(belt, a);
    model.connect(belt, b);
    model.connect(a, drain);
    model.connect(b, drain);
    model.set_rules(belt, Rules { lines: vec![RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let (mut ran, occurrences) = run(&model, everything(), 60);
    let decided = decisions(&occurrences, &mut ran);
    assert!(!decided.is_empty());
    for (time, decision) in &decided {
        assert_eq!((decision.object, &decision.answer), (belt, &Answer::Offered(vec![b])));
        assert_eq!(went_to(&occurrences, decision.mu, belt, *time), Some(b));
    }

    let mut model = crabsim::demo::cross_line();
    let fork = (0..model.object_count() as u32).find(|&id| model.name(id) == Some("Fork")).unwrap();
    let first = model.successors(fork)[0];
    model.set_rules(fork, Rules { lines: vec![RuleLine { when: Vec::new(), then: Action::To(0) }] });
    let (mut ran, occurrences) = run(&model, everything(), 600);
    let decided = decisions(&occurrences, &mut ran);
    assert!(!decided.is_empty());
    for (time, decision) in &decided {
        assert_eq!((decision.object, &decision.answer), (fork, &Answer::Offered(vec![first])));
        assert_eq!(went_to(&occurrences, decision.mu, fork, *time), Some(first));
    }
}

/// Every occurrence but the decision record's.
fn without_decisions(occurrences: Vec<Occurrence>) -> Vec<Occurrence> {
    occurrences.into_iter().filter(|o| !matches!(o.kind, OccurrenceKind::Decided { .. })).collect()
}

#[test]
fn recording_decisions_changes_no_result() {
    let mut ruled = split();
    let best = Action::Best { figure: Figure::WorkingShare, scope: RuleScope::Last(secs(600)), largest: false, among: Vec::new(), wait: true };
    ruled.model.set_rules(ruled.split, Rules { lines: vec![RuleLine { when: Vec::new(), then: best }] });
    let (timed, _, _) = plain_and_frames(None);
    let (on_plan, _, _) = plain_and_frames(Some(secs(50)));
    let mut coded = split().model;
    let s = split();
    coded.set_hooks(Box::new(ToB { a: s.a, b: s.b, noting: Arc::default() }));
    coded.set_object_hooks(s.split, ObjectHooks { distribution: Some(1), ..ObjectHooks::default() });
    let mut cross = crabsim::demo::cross_line();
    let fork = (0..cross.object_count() as u32).find(|&id| cross.name(id) == Some("Fork")).unwrap();
    let smallest = Action::Best { figure: Figure::Mus, scope: RuleScope::Now, largest: false, among: Vec::new(), wait: false };
    cross.set_rules(fork, Rules { lines: vec![RuleLine { when: Vec::new(), then: smallest }] });

    for (name, model) in [("rules", ruled.model), ("process times", timed), ("on plan", on_plan), ("code", coded), ("cross line", cross)] {
        let (plain, occurrences) = run(&model, Recording::ALL, 4 * 3600);
        let (recorded, with_decisions) = run(&model, everything(), 4 * 3600);
        assert!(with_decisions.len() > occurrences.len(), "{name}: it decided");
        assert_eq!(without_decisions(with_decisions), occurrences, "{name}");
        assert_eq!(recorded.state(), plain.state(), "{name}");
    }
}
