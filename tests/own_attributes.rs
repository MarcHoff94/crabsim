//! Objects' own attributes (ADR 0044) at the run's interface: read by rules, time lines and code,
//! set by code and from outside, before Init and during a run, observed, put back by Reset or kept,
//! with texts, in the state and the decision record.

use std::sync::{Arc, Mutex};

use crabsim::hooks::{Observed, Observer, Row, Value};
use crabsim::random_numbers::Distribution;
use crabsim::rules::{Action, Compare, Condition, Operand, RuleLine, Rules, TimeLine, TimeRules};
use crabsim::{
    CallKind, Capacity, Decision, FailureProfile, Hook, HookCall, HookError, HookRun, Hooks, ModelDescription, MuKind, ObjectAttributes, ObjectHooks, Occurrence, OccurrenceKind,
    OccurrenceType, Readout, Recording, RunError, SetTo, SimTime, SimulationRun, SourceValue,
};

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

const LIMIT: u16 = 0;
const COLOUR: u16 = 1;
const WEIGHT: u16 = 2;

type Script = dyn Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync;

#[derive(Clone)]
struct Code {
    script: Arc<Script>,
    log: Arc<Mutex<Vec<(u64, HookCall)>>>,
}

impl Code {
    fn new(script: impl Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync + 'static) -> Code {
        Code { script: Arc::new(script), log: Arc::default() }
    }

    /// Each change of an attribute an observer was called with: when, the object and the values.
    fn changes(&self) -> Vec<(u64, u32, Value, Value)> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(time, call)| match &call.kind {
                CallKind::Changed { object, mu: None, attribute: Observed::Attribute(_), old, new } => Some((*time, *object, *old, *new)),
                _ => None,
            })
            .collect()
    }
}

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        self.log.lock().unwrap().push((run.time().as_secs(), call.clone()));
        (self.script)(call, run)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

/// A Source every 10 s whose MUs weigh 1, 2, 3 and on, a Station of 1 s with a limit of 5 and a
/// colour, and two Drains after it: the light MUs go to the first, the rest to the second.
struct Sorter {
    model: ModelDescription,
    station: u32,
    light: u32,
    heavy: u32,
}

fn sorter() -> Sorter {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.declare_attribute(kind, WEIGHT, 0.0);
    model.set_mu_kind(source, kind);
    model.set_source_values(source, vec![(WEIGHT, SourceValue::Sequence)]);
    let station = model.add_station(secs(1), never());
    let light = model.add_drain();
    let heavy = model.add_drain();
    model.connect(source, station);
    model.connect(station, light);
    model.connect(station, heavy);
    model.set_texts(vec![String::new(), "blue".to_string()]);
    model.set_object_attributes(station, vec![(LIMIT, 5.0), (COLOUR, 1.0)]);
    let within = Condition::Values { left: Operand::Mu(WEIGHT), compare: Compare::AtMost, right: Operand::Object { object: station, attribute: LIMIT } };
    model.set_rules(station, Rules { lines: vec![line(vec![vec![within]], 0), line(Vec::new(), 1)] });
    Sorter { model, station, light, heavy }
}

fn line(when: Vec<Vec<Condition>>, to: usize) -> RuleLine {
    RuleLine { when, then: Action::To(to) }
}

fn taken(run: &SimulationRun, drain: u32) -> u64 {
    run.state().objects[drain as usize].statistics.mus_in
}

fn started(model: &ModelDescription) -> SimulationRun {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    run.init().unwrap();
    run
}

#[test]
fn a_rule_reads_it_and_a_change_from_outside_holds_from_then_on() {
    let Sorter { model, station, light, heavy } = sorter();
    let mut run = started(&model);
    run.advance_to(secs(105)).unwrap();
    assert_eq!((taken(&run, light), taken(&run, heavy)), (5, 5));
    run.set_object_value(station, LIMIT, SetTo::Number(12.0)).unwrap();
    run.advance_to(secs(155)).unwrap();
    assert_eq!((taken(&run, light), taken(&run, heavy)), (7, 8), "11 and 12 are light now, 13 to 15 aren't");
    assert_eq!(run.object_value(station, LIMIT), Some(12.0));
}

#[test]
fn a_time_line_reads_it_of_any_object() {
    let Sorter { mut model, station, light, .. } = sorter();
    model.set_object_attributes(light, vec![(LIMIT, 3.0)]);
    let over = Condition::Values { left: Operand::Object { object: light, attribute: LIMIT }, compare: Compare::Below, right: Operand::Mu(WEIGHT) };
    model.set_time_rules(station, TimeRules { lines: vec![TimeLine { when: vec![vec![over]], then: Some(secs(8).into()) }] });
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(65)).unwrap());
    let times: Vec<u64> = occurrences.iter().filter_map(|o| match o.kind { OccurrenceKind::WorkStarted { duration, .. } => Some(duration.as_secs()), _ => None }).collect();
    assert_eq!(times, [1, 1, 1, 8, 8, 8]);
}

#[test]
fn a_condition_on_an_attribute_its_object_lacks_never_holds() {
    let Sorter { mut model, station, light, heavy } = sorter();
    let missing = |compare| Condition::Values { left: Operand::Object { object: light, attribute: LIMIT }, compare, right: Operand::Number(0.0) };
    model.set_rules(station, Rules { lines: vec![line(vec![vec![missing(Compare::AtLeast)], vec![missing(Compare::NotEqual)], vec![missing(Compare::Below)]], 0), line(Vec::new(), 1)] });
    let mut run = started(&model);
    run.advance_to(secs(105)).unwrap();
    assert_eq!((taken(&run, light), taken(&run, heavy)), (0, 10));
}

#[test]
fn reset_puts_it_back_unless_the_changes_are_kept() {
    let Sorter { model, station, .. } = sorter();
    let mut run = started(&model);
    run.advance_to(secs(50)).unwrap();
    run.set_object_value(station, LIMIT, 9.0.into()).unwrap();
    run.set_object_value(station, COLOUR, "red".into()).unwrap();
    assert_eq!(run.object_value(station, COLOUR), Some(2.0), "after the model's two texts");
    assert_eq!(run.state().added_texts, ["red"]);
    let mut kept = run.clone();
    run.reset();
    assert_eq!((run.object_value(station, LIMIT), run.object_value(station, COLOUR)), (Some(5.0), Some(1.0)));
    assert!(run.state().added_texts.is_empty());
    kept.keep_changes_as_default();
    kept.reset();
    assert_eq!((kept.object_value(station, LIMIT), kept.object_value(station, COLOUR)), (Some(9.0), Some(2.0)));
    assert_eq!(kept.state().added_texts, ["red"], "the text a kept value is the place of stays");
}

#[test]
fn a_value_set_before_init_holds_and_reset_returns_to_the_configured_one() {
    let Sorter { model, station, light, .. } = sorter();
    let mut run = model.build(0);
    run.set_object_value(station, LIMIT, 7.0.into()).unwrap();
    run.init().unwrap();
    run.advance_to(secs(105)).unwrap();
    assert_eq!(taken(&run, light), 7);
    run.reset();
    run.init().unwrap();
    run.advance_to(secs(105)).unwrap();
    assert_eq!(taken(&run, light), 5);
}

#[test]
fn a_copy_changes_alone_and_goes_on_the_same() {
    let Sorter { model, station, .. } = sorter();
    let mut run = started(&model);
    run.advance_to(secs(50)).unwrap();
    run.set_object_value(station, COLOUR, "red".into()).unwrap();
    let mut copy = run.clone();
    assert_eq!(run.advance_to(secs(500)).unwrap(), copy.advance_to(secs(500)).unwrap());
    assert_eq!(run.state(), copy.state());
    copy.set_object_value(station, COLOUR, "green".into()).unwrap();
    copy.set_object_value(station, LIMIT, 1.0.into()).unwrap();
    assert_eq!((run.object_value(station, LIMIT), run.state().added_texts), (Some(5.0), vec!["red".to_string()]));
}

#[test]
fn what_it_cant_be_is_refused_and_changes_nothing() {
    let Sorter { model, station, light, .. } = sorter();
    let mut run = started(&model);
    assert_eq!(run.set_object_value(99, LIMIT, 1.0.into()), Err(RunError::UnknownObject(99)));
    assert_eq!(run.set_object_value(light, LIMIT, 1.0.into()), Err(RunError::NoAttribute { object: light, attribute: LIMIT }));
    for value in [f64::NAN, f64::INFINITY] {
        assert_eq!(run.set_object_value(station, LIMIT, value.into()), Err(RunError::BadValue { object: station, attribute: LIMIT }));
    }
    assert_eq!(run.object_value(station, LIMIT), Some(5.0));
}

#[test]
fn the_state_reports_it_and_a_model_without_any_reports_nothing() {
    let Sorter { model, station, .. } = sorter();
    assert_eq!(started(&model).state().object_attributes, [ObjectAttributes { object: station, values: vec![(LIMIT, 5.0), (COLOUR, 1.0)] }]);
    let mut plain = ModelDescription::new();
    plain.add_drain();
    plain.set_texts(vec!["unused".to_string()]);
    assert!(started(&plain).state().object_attributes.is_empty());
}

#[test]
fn code_reads_and_sets_it_and_its_observer_is_called_only_as_it_changes() {
    const SET: u32 = 0;
    const WATCH: u32 = 1;
    let Sorter { mut model, station, light, .. } = sorter();
    let code = Code::new(move |call, run| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            let limit = run.object_value(station, LIMIT).unwrap();
            // Every second MU raises the limit by one; the others set it to what it is.
            run.set_object_value(station, LIMIT, limit + f64::from(u8::from(mu.id % 2 == 0))).unwrap();
            assert!(run.set_object_value(light, LIMIT, 1.0).is_err());
            assert!(run.set_object_value(station, LIMIT, f64::NAN).is_err());
            let red = run.text_value("red").unwrap();
            assert_eq!(run.text(red), Some("red"));
        }
        Ok(None)
    });
    model.set_hooks(Box::new(code.clone()));
    let observer = model.add_observer(Observer::new([Row { attribute: Observed::Attribute(LIMIT), function: WATCH }]));
    model.set_object_hooks(station, ObjectHooks { on_entry: Some(Hook::new(SET)), on_change: Some(observer), ..ObjectHooks::default() });
    let mut run = started(&model);
    run.advance_to(secs(45)).unwrap();
    let changes = code.changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!((changes[0].1, changes[0].2, changes[0].3), (station, Value::Number(5.0), Value::Number(6.0)));
    assert_eq!((changes[1].2, changes[1].3), (Value::Number(6.0), Value::Number(7.0)));
    // From outside too, as the run goes on.
    run.set_object_value(station, LIMIT, 20.0.into()).unwrap();
    run.set_object_value(station, LIMIT, 20.0.into()).unwrap();
    run.advance_to(secs(46)).unwrap();
    assert_eq!(code.changes()[2..], [(45, station, Value::Number(7.0), Value::Number(20.0))]);
}

#[test]
fn a_change_calls_among_those_of_the_objects_state() {
    // The observer has a row on the state too, whose changes the run looks for after events.
    const BOTH: u32 = 1;
    let Sorter { mut model, station, .. } = sorter();
    let code = Code::new(move |call, run| {
        if let CallKind::Changed { attribute: Observed::Mus, new: Value::Int(mus), .. } = call.kind {
            run.set_object_value(station, LIMIT, mus as f64).unwrap();
        }
        Ok(None)
    });
    model.set_hooks(Box::new(code.clone()));
    let observer = model.add_observer(Observer::new([Observed::Mus, Observed::Attribute(LIMIT)].map(|attribute| Row { attribute, function: BOTH })));
    model.set_object_hooks(station, ObjectHooks { on_change: Some(observer), ..ObjectHooks::default() });
    let mut run = started(&model);
    run.advance_to(secs(35)).unwrap();
    let changes = code.changes();
    assert_eq!(changes.first().map(|&(_, _, old, new)| (old, new)), Some((Value::Number(5.0), Value::Number(1.0))));
    assert_eq!(changes.len(), 6, "1 as each MU comes and 0 as it goes: {changes:?}");
}

#[test]
fn the_decision_record_says_what_a_rule_read() {
    let Sorter { model, station, .. } = sorter();
    let mut run = model.build(0);
    run.set_recording(Recording::ALL.with(OccurrenceType::Decided));
    let mut occurrences: Vec<Occurrence> = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(15)).unwrap());
    let taken = run.take_decisions();
    let made = crabsim::decisions::made(&occurrences, &taken);
    let read: Vec<Readout> = made.iter().filter(|made| made.decision.object == station).flat_map(|made| made.decision.read.iter().map(|read| read.what.clone())).collect();
    assert!(read.contains(&Readout::ObjectAttribute { object: station, attribute: LIMIT, value: Some(5.0) }), "{read:?}");
    assert!(read.contains(&Readout::Attribute { attribute: WEIGHT, value: Some(1.0) }), "{read:?}");
}

#[test]
fn a_buffer_has_them_as_well() {
    let mut model = ModelDescription::new();
    let buffer = model.add_buffer(Capacity::Unlimited);
    model.set_object_attributes(buffer, vec![(LIMIT, 1.0)]);
    let mut run = started(&model);
    run.set_object_value(buffer, LIMIT, 2.0.into()).unwrap();
    assert_eq!(run.object_value(buffer, LIMIT), Some(2.0));
    model.set_object_attributes(buffer, Vec::new());
    assert!(model.object_attributes(buffer).is_empty());
}
