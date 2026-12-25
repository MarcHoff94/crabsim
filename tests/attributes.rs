//! MU attributes, matching parts and reading an MU's values and load (ADR 0036, spec issue 235
//! PR 2, issue 198), tested at the run's interface: Init, advance, Reset, then read occurrences
//! and state, with rules, process-time lines, Assembly and Disassembly stations and user code.

use std::sync::Arc;

use crabsim::random_numbers::Distribution;
use crabsim::rules::{Action, Compare, Condition, RuleLine, Rules, TimeLine, TimeRules};
use crabsim::{
    Assembly, CallKind, Capacity, DecidedBy, Decision, Disassembly, FailureProfile, Hook, HookCall, HookError, HookRun, Hooks, ModelDescription, MuAttributes, MuKind,
    MuKindId, ObjectHooks, Occurrence, OccurrenceKind, OccurrenceType, PartCount, PartEntry, PartsTime, Readout, Recording, RunState, Select, SimTime, SimulationRun,
    SourceValue, Start, UnloadCount, UnloadEntry, UnloadSelect,
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn never_fails() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn run_to(model: &ModelDescription, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

fn mus_in(state: &RunState, id: u32) -> u64 {
    state.objects[id as usize].statistics.mus_in
}

/// Each MU a Source made, by the Source, in order.
fn made_by(occurrences: &[Occurrence], source: u32) -> Vec<u32> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuCreated { mu_id, at, .. } if at == source => Some(mu_id),
            _ => None,
        })
        .collect()
}

/// Each MU that moved from `from` to `to`, in order.
fn moved(occurrences: &[Occurrence], from: u32, to: u32) -> Vec<u32> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuMoved { mu_id, from: f, to: t } if f == from && t == to => Some(mu_id),
            _ => None,
        })
        .collect()
}

fn value(state: &RunState, mu: u32, attribute: u16) -> Option<f64> {
    state.attributes.iter().find(|a| a.mu == mu)?.values.iter().find(|(id, _)| *id == attribute).map(|&(_, v)| v)
}

fn kind(model: &mut ModelDescription) -> MuKindId {
    model.add_separate_mu_kind(MuKind::default(), Vec::new())
}

const ORDER: u16 = 0;
const WEIGHT: u16 = 1;

#[test]
fn an_mu_gets_its_classs_defaults_and_its_sources_values_and_a_class_without_any_carries_nothing() {
    let mut model = ModelDescription::new();
    let part = kind(&mut model);
    model.declare_attribute(part, ORDER, 0.0);
    model.declare_attribute(part, WEIGHT, 2.5);
    let plain = kind(&mut model);
    let parts = model.add_source(secs(10));
    model.set_mu_kind(parts, part);
    model.set_source_values(parts, vec![(ORDER, SourceValue::Sequence)]);
    let heavy = model.add_source(secs(25));
    model.set_mu_kind(heavy, part);
    model.set_source_values(heavy, vec![(WEIGHT, SourceValue::Value(9.0)), (ORDER, SourceValue::Sequence)]);
    let plains = model.add_source(secs(10));
    model.set_mu_kind(plains, plain);
    let store = model.add_buffer(Capacity::Unlimited);
    model.connect(parts, store);
    model.connect(heavy, store);
    model.connect(plains, store);
    assert_eq!(model.attributes_of(part), &[(ORDER, 0.0), (WEIGHT, 2.5)]);

    let (run, occurrences) = run_to(&model, 55);
    let state = run.state();
    // Each Source counts its own sequence from 1, and only MUs of the declaring class have values.
    let from_parts: Vec<_> = made_by(&occurrences, parts).iter().map(|&mu| (value(&state, mu, ORDER), value(&state, mu, WEIGHT))).collect();
    assert_eq!(from_parts, (1..=from_parts.len()).map(|n| (Some(n as f64), Some(2.5))).collect::<Vec<_>>());
    assert!(from_parts.len() >= 5);
    let from_heavy: Vec<_> = made_by(&occurrences, heavy).iter().map(|&mu| (value(&state, mu, ORDER), value(&state, mu, WEIGHT))).collect();
    assert_eq!(from_heavy, vec![(Some(1.0), Some(9.0)), (Some(2.0), Some(9.0)), (Some(3.0), Some(9.0))]);
    let plain_made = made_by(&occurrences, plains);
    assert!(!plain_made.is_empty());
    assert!(plain_made.iter().all(|&mu| state.attributes.iter().all(|a| a.mu != mu)));
    assert_eq!(state.attributes.len(), from_parts.len() + from_heavy.len());
    assert!(state.attributes.windows(2).all(|w| w[0].mu < w[1].mu), "sorted by MU");
}

#[test]
fn a_model_without_attributes_reports_none_and_a_drain_forgets_an_mus_values() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let store = model.add_buffer(Capacity::Unlimited);
    model.connect(source, store);
    let (run, _) = run_to(&model, 100);
    assert!(run.state().attributes.is_empty());

    let mut model = ModelDescription::new();
    let part = kind(&mut model);
    model.declare_attribute(part, ORDER, 1.0);
    let source = model.add_source(secs(10));
    model.set_mu_kind(source, part);
    let station = model.add_station(secs(15), never_fails());
    let out = model.add_drain();
    model.connect(source, station);
    model.connect(station, out);
    let (run, _) = run_to(&model, 1000);
    let state = run.state();
    assert!(mus_in(&state, out) > 50);
    // Only the MUs still in the run keep values: the one in the Station and the one waiting in
    // the Source.
    let in_run: usize = state.objects.iter().map(|o| o.contents.len()).sum();
    assert_eq!(state.attributes.len(), in_run);
    assert!(in_run <= 2, "{in_run}");
}

#[test]
fn reset_starts_the_sequences_again_and_a_checkpoint_carries_the_values() {
    let mut model = ModelDescription::new();
    let part = kind(&mut model);
    model.declare_attribute(part, ORDER, 0.0);
    let source = model.add_source(secs(10));
    model.set_mu_kind(source, part);
    model.set_source_values(source, vec![(ORDER, SourceValue::Sequence)]);
    let store = model.add_buffer(Capacity::Unlimited);
    model.connect(source, store);
    let mut run = model.build(0);
    run.init().unwrap();
    run.advance_to(secs(50)).unwrap();
    let checkpoint = run.clone();
    run.advance_to(secs(100)).unwrap();
    let mut again = checkpoint;
    again.advance_to(secs(100)).unwrap();
    assert_eq!(again.state(), run.state());
    let first: Vec<MuAttributes> = run.state().attributes;
    run.reset();
    assert!(run.state().attributes.is_empty());
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    assert_eq!(run.state().attributes, first, "the same MUs with the same numbers, from 1 again");
    assert_eq!(first.iter().map(|a| a.values[0].1).collect::<Vec<_>>(), (1..=first.len()).map(|n| n as f64).collect::<Vec<_>>());
}

/// A Source of parts numbered 1, 2, 3 by `order` every 10 s into a Split working no time, A and B
/// after it, then a Drain.
struct Split {
    model: ModelDescription,
    split: u32,
    a: u32,
    b: u32,
}

fn split() -> Split {
    let mut model = ModelDescription::new();
    let part = kind(&mut model);
    model.declare_attribute(part, ORDER, 0.0);
    let source = model.add_source(secs(10));
    model.set_mu_kind(source, part);
    model.set_source_values(source, vec![(ORDER, SourceValue::Sequence)]);
    let split = model.add_station(SimTime::ZERO, never_fails());
    let a = model.add_station(secs(1), never_fails());
    let b = model.add_station(secs(1), never_fails());
    let out = model.add_drain();
    model.connect(source, split);
    model.connect(split, a);
    model.connect(split, b);
    model.connect(a, out);
    model.connect(b, out);
    Split { model, split, a, b }
}

#[test]
fn a_rule_reads_the_mus_attribute_and_an_mu_without_it_holds_nothing() {
    let mut s = split();
    let first_three = Condition::Attribute { attribute: ORDER, compare: Compare::AtMost, value: 3.0 };
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: vec![vec![first_three]], then: Action::To(0) }, RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let (run, _) = run_to(&s.model, 1000);
    let state = run.state();
    assert_eq!(mus_in(&state, s.a), 3);
    assert!(mus_in(&state, s.b) > 90);

    // An attribute the class lacks holds nothing, whatever it is compared with.
    let lacking = Condition::Attribute { attribute: WEIGHT, compare: Compare::NotEqual, value: 3.0 };
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: vec![vec![lacking]], then: Action::To(0) }, RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let (run, _) = run_to(&s.model, 1000);
    assert_eq!(mus_in(&run.state(), s.a), 0);
}

#[test]
fn a_process_time_line_reads_the_mus_attribute() {
    let mut s = split();
    let odd_late = Condition::Attribute { attribute: ORDER, compare: Compare::Above, value: 2.0 };
    s.model.set_rules(s.split, Rules { lines: vec![RuleLine { when: Vec::new(), then: Action::To(0) }] });
    s.model.set_time_rules(s.a, TimeRules { lines: vec![TimeLine { when: vec![vec![odd_late]], then: Some(secs(7).into()) }] });
    let (_, occurrences) = run_to(&s.model, 60);
    let worked: Vec<u64> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::WorkStarted { at, duration, .. } if at == s.a => Some(duration.as_secs()),
            _ => None,
        })
        .collect();
    assert_eq!(&worked[..4], &[1, 1, 7, 7]);
}

/// Frames from two Sources, those of the first wanting one part and those of the second two (their
/// `order` attribute), into an Assembly station whose part count is that attribute, a Split after
/// it, then a Drain.
struct Frames {
    model: ModelDescription,
    one: u32,
    two: u32,
    assembly: u32,
    split: u32,
    a: u32,
    b: u32,
}

fn frames() -> Frames {
    let mut model = ModelDescription::new();
    let frame = kind(&mut model);
    model.set_capacity(frame, 4);
    model.declare_attribute(frame, ORDER, 0.0);
    let part = kind(&mut model);
    let one = model.add_source(secs(20));
    model.set_mu_kind(one, frame);
    model.set_source_values(one, vec![(ORDER, SourceValue::Value(1.0))]);
    let two = model.add_source(secs(20));
    model.set_mu_kind(two, frame);
    model.set_source_values(two, vec![(ORDER, SourceValue::Value(2.0))]);
    let parts = model.add_source(secs(1));
    model.set_mu_kind(parts, part);
    let assembly = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry { select: Select::Kinds(vec![part]), count: PartCount::Attribute(ORDER), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let split = model.add_station(SimTime::ZERO, never_fails());
    let a = model.add_station(SimTime::ZERO, never_fails());
    let b = model.add_station(SimTime::ZERO, never_fails());
    let out = model.add_drain();
    model.connect(one, assembly);
    model.connect(two, assembly);
    model.connect(parts, assembly);
    model.connect(assembly, split);
    model.connect(split, a);
    model.connect(split, b);
    model.connect(a, out);
    model.connect(b, out);
    Frames { model, one, two, assembly, split, a, b }
}

#[test]
fn a_part_count_can_be_the_main_mus_attribute_and_a_rule_reads_its_load() {
    let mut f = frames();
    let full = Condition::Load { kinds: Vec::new(), compare: Compare::AtLeast, value: 2.0 };
    f.model.set_rules(f.split, Rules { lines: vec![RuleLine { when: vec![vec![full]], then: Action::To(0) }, RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let (run, occurrences) = run_to(&f.model, 2000);
    // Frames wanting two parts go to A, those wanting one to B.
    let to_a = moved(&occurrences, f.split, f.a);
    let to_b = moved(&occurrences, f.split, f.b);
    let ones = made_by(&occurrences, f.one);
    let twos = made_by(&occurrences, f.two);
    assert!(to_a.len() > 20 && to_b.len() > 20, "{} {}", to_a.len(), to_b.len());
    assert!(to_a.iter().all(|mu| twos.contains(mu)));
    assert!(to_b.iter().all(|mu| ones.contains(mu)));
    let loaded_on = |frame: u32| occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Loaded { carrier, .. } if carrier == frame)).count();
    assert!(to_a.iter().all(|&frame| loaded_on(frame) == 2));
    assert!(to_b.iter().all(|&frame| loaded_on(frame) == 1));
    let _ = (run, f.assembly);

    // A load of a kind nothing carries is 0.
    let frame_kinds = Condition::Load { kinds: vec![0], compare: Compare::AtLeast, value: 1.0 };
    f.model.set_rules(f.split, Rules { lines: vec![RuleLine { when: vec![vec![frame_kinds]], then: Action::To(0) }, RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let (run, _) = run_to(&f.model, 2000);
    assert_eq!(mus_in(&run.state(), f.a), 0);
}

#[test]
fn the_decision_record_keeps_the_attribute_and_load_a_rule_read() {
    let mut f = frames();
    let full = Condition::Load { kinds: Vec::new(), compare: Compare::AtLeast, value: 2.0 };
    let first = Condition::Attribute { attribute: ORDER, compare: Compare::Equal, value: 1.0 };
    f.model.set_rules(f.split, Rules { lines: vec![RuleLine { when: vec![vec![first, full]], then: Action::To(0) }, RuleLine { when: Vec::new(), then: Action::To(1) }] });
    let mut run = f.model.build(0);
    run.set_recording(Recording::ALL.with(OccurrenceType::Decided));
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(200)).unwrap());
    let taken = run.take_decisions();
    let made = crabsim::decisions::made(&occurrences, &taken);
    let by_rules: Vec<_> = made.iter().filter(|m| m.decision.by == DecidedBy::Rules && m.decision.object == f.split).collect();
    assert!(!by_rules.is_empty());
    for m in by_rules {
        let order = if made_by(&occurrences, f.one).contains(&m.decision.mu) { 1.0 } else { 2.0 };
        let what: Vec<&Readout> = m.decision.read.iter().map(|r| &r.what).collect();
        if order == 1.0 {
            // Both conditions read: the attribute held, so the load was read too.
            assert_eq!(what, vec![&Readout::Attribute { attribute: ORDER, value: Some(1.0) }, &Readout::Load { kinds: Vec::new(), count: 1 }]);
        } else {
            assert_eq!(what, vec![&Readout::Attribute { attribute: ORDER, value: Some(2.0) }]);
        }
    }
}

const SET_ORDER: u32 = 1;
const LOAD: u32 = 2;
const UNLOAD: u32 = 3;

type Script = dyn Fn(&HookCall, &mut HookRun<'_>, &mut u64) -> Result<Option<Decision>, HookError> + Send + Sync;

/// User code written in Rust for a test, keeping one number between calls.
#[derive(Clone)]
struct Code {
    script: Arc<Script>,
    memory: u64,
}

impl Code {
    fn new(script: impl Fn(&HookCall, &mut HookRun<'_>, &mut u64) -> Result<Option<Decision>, HookError> + Send + Sync + 'static) -> Code {
        Code { script: Arc::new(script), memory: 0 }
    }
}

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        (self.script)(call, run, &mut self.memory)
    }
    fn clear(&mut self) {
        self.memory = 0;
    }
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

fn entered(call: &HookCall) -> u32 {
    match &call.kind {
        CallKind::Entry { mu, .. } => mu.id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_buffer_offers_the_next_part_that_matches_when_its_first_is_refused() {
    let mut model = ModelDescription::new();
    let frame = kind(&mut model);
    model.set_capacity(frame, 1);
    model.declare_attribute(frame, ORDER, 0.0);
    let part = kind(&mut model);
    model.declare_attribute(part, ORDER, 0.0);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    model.set_source_values(frames, vec![(ORDER, SourceValue::Sequence)]);
    let parts = model.add_source(secs(4));
    model.set_mu_kind(parts, part);
    let waiting = model.add_buffer(Capacity::Unlimited);
    let assembly = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::From(frames),
            parts: vec![PartEntry { select: Select::From(waiting), count: PartCount::Fixed(1), matching: Some(ORDER), process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let done = model.add_buffer(Capacity::Unlimited);
    model.connect(frames, assembly);
    model.connect(parts, waiting);
    model.connect(waiting, assembly);
    model.connect(assembly, done);
    // Parts come numbered 2, 1, 4, 3, 6, 5: the first in the Buffer is often the wrong one.
    let code = Code::new(|call, run, made| {
        *made += 1;
        let order = if *made % 2 == 1 { *made + 1 } else { *made - 1 };
        run.set_mu_value(entered(call), ORDER, order as f64).unwrap();
        Ok(None)
    });
    model.set_hooks(Box::new(code));
    model.set_object_hooks(waiting, ObjectHooks { on_entry: Some(Hook::new(SET_ORDER)), ..ObjectHooks::default() });

    let (run, _) = run_to(&model, 1000);
    let state = run.state();
    assert!(state.loads.len() > 90, "every frame got its part: {}", state.loads.len());
    for load in &state.loads {
        assert_eq!(load.carried.len(), 1);
        let carried = load.carried[0].mu_id;
        assert_eq!(value(&state, load.carrier, ORDER), value(&state, carried, ORDER), "frame {} carries part {carried}", load.carrier);
    }
}

#[test]
fn a_disassembly_station_unloads_by_an_attributes_value() {
    let mut model = ModelDescription::new();
    let pallet = kind(&mut model);
    model.set_capacity(pallet, 2);
    let product = kind(&mut model);
    model.declare_attribute(product, ORDER, 0.0);
    let pallets = model.add_source(secs(1));
    model.set_mu_kind(pallets, pallet);
    model.set_source_limit(pallets, Some(2));
    let store = model.add_buffer(Capacity::Unlimited);
    let reds = model.add_source(secs(3));
    model.set_mu_kind(reds, product);
    model.set_source_values(reds, vec![(ORDER, SourceValue::Value(1.0))]);
    let blues = model.add_source(secs(5));
    model.set_mu_kind(blues, product);
    model.set_source_values(blues, vec![(ORDER, SourceValue::Value(2.0))]);
    let assembly = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::From(store),
            parts: vec![PartEntry { select: Select::Kinds(vec![product]), count: PartCount::Fixed(2), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let disassembly = model.add_disassembly_station(
        secs(1),
        never_fails(),
        Disassembly {
            unload: vec![
                UnloadEntry { select: UnloadSelect::Where { attribute: ORDER, equals: 1.0 }, count: UnloadCount::All, exit: 1 },
                UnloadEntry { select: UnloadSelect::Where { attribute: ORDER, equals: 2.0 }, count: UnloadCount::All, exit: 2 },
            ],
        },
    );
    let red_out = model.add_drain();
    let blue_out = model.add_drain();
    model.connect(pallets, store);
    model.connect(store, assembly);
    model.connect(reds, assembly);
    model.connect(blues, assembly);
    model.connect(disassembly, store);
    model.connect(disassembly, red_out);
    model.connect(disassembly, blue_out);
    model.connect(assembly, disassembly);
    let (_, occurrences) = run_to(&model, 2000);
    let red = made_by(&occurrences, reds);
    let blue = made_by(&occurrences, blues);
    let to_red = moved(&occurrences, disassembly, red_out);
    let to_blue = moved(&occurrences, disassembly, blue_out);
    assert!(to_red.len() > 50 && to_blue.len() > 50, "{} {}", to_red.len(), to_blue.len());
    assert!(to_red.iter().all(|mu| red.contains(mu)));
    assert!(to_blue.iter().all(|mu| blue.contains(mu)));
    assert_eq!(moved(&occurrences, disassembly, store).len(), moved(&occurrences, assembly, disassembly).len(), "every pallet goes back");
}

#[test]
fn code_loads_an_mu_onto_a_carrier_and_unloads_it_somewhere_else() {
    let mut model = ModelDescription::new();
    let item = kind(&mut model);
    model.declare_attribute(item, ORDER, 0.0);
    let boxes = kind(&mut model);
    model.set_capacity(boxes, 1);
    let items = model.add_source(secs(10));
    model.set_mu_kind(items, item);
    let shelf = model.add_buffer(Capacity::Unlimited);
    let box_source = model.add_source(secs(10));
    model.set_mu_kind(box_source, boxes);
    let packing = model.add_station(secs(5), never_fails());
    let unpacking = model.add_station(secs(5), never_fails());
    let out = model.add_drain();
    let unpacked = model.add_buffer(Capacity::Unlimited);
    model.connect(items, shelf);
    model.connect(box_source, packing);
    model.connect(packing, unpacking);
    model.connect(unpacking, out);
    let code = Code::new(move |call, run, waiting| {
        let mu = entered(call);
        match call.function {
            // An item on the shelf waits for the next box.
            SET_ORDER => *waiting = u64::from(mu),
            LOAD if *waiting != 0 => {
                let waited = *waiting as u32;
                assert!(run.load_onto(mu, mu, None).is_err(), "not onto itself");
                assert!(run.load_onto(waited, waited, None).is_err(), "an item is no carrier");
                run.load_onto(waited, mu, None).unwrap();
                assert!(run.load_onto(waited, mu, None).is_err(), "it is carried already");
                assert!(run.set_mu_value(mu, ORDER, 1.0).is_err(), "a box has no order");
                run.set_mu_value(waited, ORDER, 7.0).unwrap();
                assert_eq!(run.mu_value(waited, ORDER), Some(7.0));
                assert_eq!(run.load_of(mu), vec![(0, waited)]);
                *waiting = 0;
            }
            UNLOAD => {
                for (_, carried) in run.load_of(mu) {
                    assert!(run.unload_to(carried, out + 100).is_err(), "no such object");
                    run.unload_to(carried, unpacked).unwrap();
                    assert!(run.unload_to(carried, unpacked).is_err(), "it is no longer carried");
                }
            }
            _ => {}
        }
        Ok(None)
    });
    model.set_hooks(Box::new(code));
    let on = |function| ObjectHooks { on_entry: Some(Hook::new(function)), ..ObjectHooks::default() };
    model.set_object_hooks(shelf, on(SET_ORDER));
    model.set_object_hooks(packing, on(LOAD));
    model.set_object_hooks(unpacking, on(UNLOAD));

    let (run, occurrences) = run_to(&model, 1000);
    let state = run.state();
    let loaded = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Loaded { .. })).count();
    let unloaded = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Unloaded { .. })).count();
    assert!(loaded > 90, "{loaded}");
    assert!(unloaded + 1 >= loaded, "{unloaded} of {loaded}");
    // The unloaded items wait on the unpacked Buffer with the value code gave them; only boxes
    // reached the Drain.
    let held = &state.objects[unpacked as usize].contents;
    assert_eq!(held.len(), unloaded);
    assert!(held.iter().all(|&mu| value(&state, mu, ORDER) == Some(7.0)));
    assert!(moved(&occurrences, unpacking, out).iter().all(|mu| made_by(&occurrences, box_source).contains(mu)));
    let _ = run;
}

#[test]
fn a_watch_compares_each_entering_mus_attribute_and_skips_an_mu_without_it() {
    use crabsim::watch::{Watch, Watched};
    let s = split();
    // MUs 1, 2, 3, … carry `order` 1, 2, 3, …: those past 3 break `order <= 3` entering `a` or `b`.
    let watch = |object: u32, attribute: u16| Watch { object, watched: Watched::Attribute { attribute, compare: Compare::AtMost, value: 3.0 }, inside: true };
    let mut run = s.model.build(0);
    run.watch(vec![watch(s.a, ORDER), watch(s.b, ORDER), watch(s.a, WEIGHT)]);
    run.init().unwrap();
    run.advance_to(secs(1000)).unwrap();
    let state = run.state();
    let entered = mus_in(&state, s.a) + mus_in(&state, s.b);
    let broken = state.watches[0].breaks + state.watches[1].breaks;
    assert_eq!(broken, entered - 3);
    let first = [state.watches[0].first, state.watches[1].first].into_iter().flatten().min_by_key(|first| first.time).unwrap();
    assert_eq!(first.mu, 4);
    // Their class has no `weight`: nothing to judge.
    assert_eq!(state.watches[2].breaks, 0);
}
