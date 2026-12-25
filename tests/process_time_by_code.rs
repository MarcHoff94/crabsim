//! A Station's process time by code (ADR 0044) at the run's interface: asked once per MU as it
//! enters, before the hook on entry, a plan step's own time winning, with capacity, handling
//! times, an interruption and parts, for an MU code unloads, in the decision record, and the same
//! again after Reset and from a copy.

use std::sync::{Arc, Mutex};

use crabsim::random_numbers::Distribution;
use crabsim::routing::PlanStep;
use crabsim::rules::{TimeLine, TimeRules};
use crabsim::{
    Answer, Assembly, CallKind, Capacity, DecidedBy, Decision, EventType, FailureProfile, Hook, HookCall, HookError, HookRun, Hooks, Indexing, ModelDescription, MuKind, ObjectHooks,
    Occurrence, OccurrenceKind, OccurrenceType, PartCount, PartEntry, PartsTime, Recording, Select, SimTime, SimulationRun, Start, StartMode,
};

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

const TIME: u32 = 1;
const ON_ENTRY: u32 = 2;

type Script = dyn Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync;

#[derive(Clone)]
struct Code {
    script: Arc<Script>,
    /// The MU of every call for a time, and when.
    asked: Arc<Mutex<Vec<(u64, u32, u32)>>>,
}

impl Code {
    fn new(script: impl Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync + 'static) -> Code {
        Code { script: Arc::new(script), asked: Arc::default() }
    }

    /// Answers the MU's id in seconds, whichever function is called.
    fn by_id() -> Code {
        Code::new(|call, _| match &call.kind {
            CallKind::ProcessTime { mu, .. } => Ok(Some(Decision::Time(secs(u64::from(mu.id))))),
            _ => Ok(None),
        })
    }
}

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        if let CallKind::ProcessTime { object, mu } = &call.kind {
            self.asked.lock().unwrap().push((run.time().as_secs(), *object, mu.id));
        }
        (self.script)(call, run)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

fn by_code() -> ObjectHooks {
    ObjectHooks { process_time: Some(TIME), ..ObjectHooks::default() }
}

/// A Source every 100 s, a Station of 20 s whose time code gives, and a Drain.
fn line(code: &Code) -> (ModelDescription, u32) {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(100));
    let mill = model.add_station(secs(20), never());
    let drain = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, drain);
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(mill, by_code());
    (model, mill)
}

fn start(model: &ModelDescription) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let occurrences = run.init().unwrap();
    (run, occurrences)
}

fn run(model: &ModelDescription, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let (mut run, mut occurrences) = start(model);
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// When each MU came into `at` and when its work there finished, in seconds, in the order they
/// finished.
fn worked(occurrences: &[Occurrence], at: u32) -> Vec<(u32, u64, u64)> {
    let mut entered = std::collections::HashMap::new();
    let mut worked = Vec::new();
    for occurrence in occurrences {
        match occurrence.kind {
            OccurrenceKind::MuMoved { mu_id, to, .. } if to == at => {
                entered.insert(mu_id, occurrence.time.as_secs());
            }
            OccurrenceKind::WorkFinished { mu_id, at: station } if station == at => worked.push((mu_id, entered.get(&mu_id).copied().unwrap_or(0), occurrence.time.as_secs())),
            _ => {}
        }
    }
    worked
}

#[test]
fn code_gives_each_mu_its_time_and_is_asked_once_as_it_enters() {
    let code = Code::by_id();
    let (model, mill) = line(&code);
    let (run, occurrences) = run(&model, 1050);
    let worked = worked(&occurrences, mill);
    assert_eq!(worked.len(), 10);
    for &(mu, entered, finished) in &worked {
        assert_eq!(finished - entered, u64::from(mu));
    }
    let asked = code.asked.lock().unwrap();
    assert_eq!(*asked, worked.iter().map(|&(mu, entered, _)| (entered, mill, mu)).collect::<Vec<_>>(), "once each, as it entered");
    let busy: u64 = worked.iter().map(|&(mu, ..)| u64::from(mu)).sum();
    let share = run.state().objects[mill as usize].statistics.time_busy.as_secs();
    assert_eq!(share, busy, "the statistics count the time given, not the Station's own");
}

#[test]
fn a_time_longer_shorter_and_none_at_all_all_hold() {
    let code = Code::new(|call, _| match &call.kind {
        CallKind::ProcessTime { mu, .. } => Ok(match mu.id % 3 {
            0 => Some(Decision::Time(SimTime::ZERO)),
            1 => Some(Decision::Time(secs(150))),
            _ => Some(Decision::Default),
        }),
        _ => Ok(None),
    });
    let (model, mill) = line(&code);
    let (_, occurrences) = run(&model, 2000);
    let worked = worked(&occurrences, mill);
    assert!(worked.len() > 10);
    for (mu, entered, finished) in worked {
        assert_eq!(finished - entered, [0, 150, 20][mu as usize % 3], "MU {mu}");
    }
}

#[test]
fn a_hook_on_entry_runs_after_it_and_may_still_change_the_time() {
    let code = Code::new(|call, run| match &call.kind {
        CallKind::ProcessTime { .. } => Ok(Some(Decision::Time(secs(30)))),
        CallKind::Entry { object, mu, .. } => {
            if mu.id % 2 == 0 {
                run.set_work_time(*object, mu.id, secs(5)).unwrap();
            }
            Ok(None)
        }
        _ => Ok(None),
    });
    let (mut model, mill) = line(&code);
    model.set_object_hooks(mill, ObjectHooks { on_entry: Some(Hook::new(ON_ENTRY)), ..by_code() });
    let (_, occurrences) = run(&model, 1050);
    let worked = worked(&occurrences, mill);
    assert_eq!(worked.len(), 10);
    for (mu, entered, finished) in worked {
        assert_eq!(finished - entered, if mu % 2 == 0 { 5 } else { 30 }, "MU {mu}");
    }
}

#[test]
fn a_plan_steps_own_time_wins_and_code_isnt_asked() {
    let code = Code::by_id();
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(100));
    let first = model.add_station(secs(20), never());
    let second = model.add_station(secs(20), never());
    let drain = model.add_drain();
    for (from, to) in [(source, first), (first, second), (second, drain)] {
        model.connect(from, to);
    }
    let steps = [(first, Some(secs(7))), (second, None), (drain, None)].map(|(object, process_time)| PlanStep { at: model.add_destination(&[object]), process_time });
    let kind = model.add_mu_kind_with_plan(MuKind::default(), steps.to_vec());
    model.set_mu_kind(source, kind);
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(first, by_code());
    model.set_object_hooks(second, by_code());
    let (_, occurrences) = run(&model, 1000);
    assert!(worked(&occurrences, first).iter().all(|&(_, entered, finished)| finished - entered == 7));
    assert!(worked(&occurrences, second).iter().all(|&(mu, entered, finished)| finished - entered == u64::from(mu)));
    let asked = code.asked.lock().unwrap();
    assert!(asked.len() > 5 && asked.iter().all(|&(_, object, _)| object == second), "{asked:?}");
}

#[test]
fn code_wins_over_the_stations_lines_which_an_answer_of_default_leaves() {
    let code = Code::new(|call, _| match &call.kind {
        CallKind::ProcessTime { mu, .. } if mu.id % 2 == 0 => Ok(Some(Decision::Time(secs(3)))),
        _ => Ok(None),
    });
    let (mut model, mill) = line(&code);
    model.set_time_rules(mill, TimeRules { lines: vec![TimeLine { when: Vec::new(), then: Some(secs(50).into()) }] });
    let (_, occurrences) = run(&model, 1000);
    for (mu, entered, finished) in worked(&occurrences, mill) {
        assert_eq!(finished - entered, if mu % 2 == 0 { 3 } else { 50 }, "MU {mu}");
    }
}

#[test]
fn a_station_with_capacity_works_on_each_mu_for_its_own_time() {
    let code = Code::by_id();
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let mill = model.add_station(secs(20), never());
    model.set_station_capacity(mill, 4, StartMode::Individual);
    let drain = model.add_drain();
    model.connect(source, mill);
    model.connect(mill, drain);
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(mill, by_code());
    let (_, occurrences) = run(&model, 200);
    let worked = worked(&occurrences, mill);
    assert!(worked.len() > 10);
    for (mu, entered, finished) in worked {
        assert_eq!(finished - entered, u64::from(mu), "MU {mu}");
    }
}

#[test]
fn a_batch_takes_the_time_code_gave_its_mus() {
    let code = Code::new(|call, _| match &call.kind {
        CallKind::ProcessTime { .. } => Ok(Some(Decision::Time(secs(45)))),
        _ => Ok(None),
    });
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(1));
    let oven = model.add_station(secs(20), never());
    model.set_station_capacity(oven, 3, StartMode::Batch);
    let drain = model.add_drain();
    model.connect(source, oven);
    model.connect(oven, drain);
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(oven, by_code());
    let (_, occurrences) = run(&model, 300);
    let worked = worked(&occurrences, oven);
    assert!(worked.len() >= 9, "{worked:?}");
    for batch in worked.as_chunks::<3>().0 {
        let last_in = batch.iter().map(|&(_, entered, _)| entered).max().unwrap();
        assert!(batch.iter().all(|&(_, _, finished)| finished == last_in + 45), "{batch:?}");
    }
}

#[test]
fn the_time_given_as_an_mu_is_loaded_begins_once_it_is() {
    let code = Code::by_id();
    let (mut model, mill) = line(&code);
    model.set_handling_times(mill, secs(4), secs(6));
    let (_, occurrences) = run(&model, 1050);
    let worked = worked(&occurrences, mill);
    assert!(worked.len() > 5);
    for (mu, entered, finished) in worked {
        assert_eq!(finished - entered, 4 + u64::from(mu), "MU {mu}");
    }
}

#[test]
fn the_time_given_holds_through_a_stop_begun_before_the_mu_came_or_during_its_work() {
    for (from, to) in [(90, 140), (110, 160)] {
        let code = Code::new(|_, _| Ok(Some(Decision::Time(secs(40)))));
        let (model, mill) = line(&code);
        let (mut run, mut occurrences) = start(&model);
        run.schedule_event(secs(from), EventType::PauseOn, mill).unwrap();
        run.schedule_event(secs(to), EventType::PauseOff, mill).unwrap();
        occurrences.extend(run.advance_to(secs(199)).unwrap());
        let worked = worked(&occurrences, mill);
        let done = if from < 100 { 140 + 40 } else { 100 + 40 + 50 };
        assert_eq!(worked.iter().map(|&(_, _, finished)| finished).collect::<Vec<_>>(), [done], "stopped from {from}");
    }
}

#[test]
fn an_assembly_station_asks_for_its_main_mu_alone() {
    for start_mode in [Start::AllParts, Start::EachPart] {
        let code = Code::by_id();
        let mut model = ModelDescription::new();
        let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
        model.set_capacity(frame, 2);
        let frames = model.add_source(secs(100));
        model.set_mu_kind(frames, frame);
        let parts = model.add_source(secs(30));
        let store = model.add_buffer(Capacity::Unlimited);
        let assembly = model.add_assembly_station(
            secs(20),
            never(),
            Assembly { main: Select::From(frames), parts: vec![PartEntry { select: Select::From(store), count: PartCount::Fixed(2), matching: None, process_time: None }], start: start_mode, time: PartsTime::Station },
        );
        let drain = model.add_drain();
        for (from, to) in [(frames, assembly), (parts, store), (store, assembly), (assembly, drain)] {
            model.connect(from, to);
        }
        model.set_hooks(Box::new(code.clone()));
        model.set_object_hooks(assembly, by_code());
        let (_, occurrences) = run(&model, 2000);
        let mains: Vec<u32> = occurrences.iter().filter_map(|o| match o.kind { OccurrenceKind::MuMoved { mu_id, from, to } if from == frames && to == assembly => Some(mu_id), _ => None }).collect();
        let asked: Vec<u32> = code.asked.lock().unwrap().iter().map(|&(_, _, mu)| mu).collect();
        assert!(mains.len() > 5);
        assert_eq!(asked, mains, "{start_mode:?}");
        // The main MU's own work is as long as code said: with every part in, or at once, the
        // parts' work, of the Station's time, following as they come.
        for &main in &mains[..mains.len() - 1] {
            let begun: Vec<SimTime> = occurrences
                .iter()
                .filter_map(|o| match o.kind {
                    OccurrenceKind::WorkStarted { mu_id, at, duration } if at == assembly && mu_id == main => Some(duration),
                    _ => None,
                })
                .collect();
            assert!(begun.contains(&secs(u64::from(main))), "{start_mode:?}, MU {main}: {begun:?}");
            if start_mode == Start::AllParts {
                assert_eq!(begun.last(), Some(&secs(u64::from(main))));
            }
        }
    }
}

#[test]
fn an_indexing_table_isnt_asked_since_its_places_have_their_own_times() {
    let code = Code::by_id();
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(100));
    let table = model.add_indexing_table(Indexing::new(vec![secs(5), secs(6)], 0, 1, secs(1)), never());
    let drain = model.add_drain();
    model.connect(source, table);
    model.connect(table, drain);
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(table, by_code());
    run(&model, 1000);
    assert!(code.asked.lock().unwrap().is_empty());
}

#[test]
fn an_mu_code_unloads_into_a_station_is_given_its_time() {
    const LOADER: u32 = 7;
    let code = Code::new(|call, run| match &call.kind {
        CallKind::ProcessTime { .. } => Ok(Some(Decision::Time(secs(33)))),
        // The pallet entering the Buffer unloads what it carries into the mill.
        CallKind::Entry { object, mu, .. } => {
            let carried = run.load_of(mu.id).first().map(|&(_, carried)| carried);
            if let Some(carried) = carried {
                run.unload_to(carried, *object + 1).unwrap();
            }
            Ok(None)
        }
        _ => Ok(None),
    });
    let mut model = ModelDescription::new();
    let pallet = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(pallet, 1);
    let pallets = model.add_source(secs(100));
    model.set_mu_kind(pallets, pallet);
    let parts = model.add_source(secs(100));
    let store = model.add_buffer(Capacity::Unlimited);
    let assembly = model.add_assembly_station(
        secs(1),
        never(),
        Assembly { main: Select::From(pallets), parts: vec![PartEntry { select: Select::From(store), count: PartCount::Fixed(1), matching: None, process_time: None }], start: Start::AllParts, time: PartsTime::Station },
    );
    let buffer = model.add_buffer(Capacity::Unlimited);
    let mill = model.add_station(secs(20), never());
    let lines = model.add_station(secs(20), never());
    let drain = model.add_drain();
    for (from, to) in [(pallets, assembly), (parts, store), (store, assembly), (assembly, buffer), (buffer, lines), (mill, drain), (lines, drain)] {
        model.connect(from, to);
    }
    model.set_hooks(Box::new(code.clone()));
    model.set_object_hooks(buffer, ObjectHooks { on_entry: Some(Hook::new(LOADER)), ..ObjectHooks::default() });
    let finished_after = |model: &ModelDescription| {
        let (_, occurrences) = run(model, 1000);
        let unloaded: Vec<u64> = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::Unloaded { .. })).map(|o| o.time.as_secs()).collect();
        let finished: Vec<u64> = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::WorkFinished { at, .. } if at == mill)).map(|o| o.time.as_secs()).collect();
        assert!(finished.len() > 5);
        unloaded.iter().zip(&finished).map(|(from, to)| to - from).collect::<Vec<_>>()
    };
    assert!(finished_after(&model).iter().all(|&took| took == 20));
    // The Station's lines give it a time as they do any MU that enters, and so does its code.
    model.set_time_rules(mill, TimeRules { lines: vec![TimeLine { when: Vec::new(), then: Some(secs(11).into()) }] });
    assert!(finished_after(&model).iter().all(|&took| took == 11));
    model.set_object_hooks(mill, by_code());
    assert!(finished_after(&model).iter().all(|&took| took == 33));
}

#[test]
fn an_answer_that_is_no_time_ends_the_run_and_so_does_a_time_from_a_distribution() {
    let code = Code::new(|_, _| Ok(Some(Decision::Hold)));
    let (model, mill) = line(&code);
    let mut run = model.build(0);
    run.init().unwrap();
    let error = run.advance_to(secs(200)).unwrap_err();
    assert!(error.to_string().contains("the process time by code"), "{error}");
    assert!(error.to_string().contains("not how long it is worked on"), "{error}");

    let code = Code::new(|_, _| Ok(Some(Decision::Time(secs(1)))));
    let (mut model, _) = line(&code);
    model.set_object_hooks(mill, ObjectHooks { distribution: Some(TIME), ..ObjectHooks::default() });
    let mut run = model.build(0);
    run.init().unwrap();
    let error = run.advance_to(secs(200)).unwrap_err().to_string();
    assert!(error.contains("not where the MU goes"), "{error}");
}

#[test]
fn the_decision_record_says_code_gave_the_time() {
    let code = Code::by_id();
    let (model, mill) = line(&code);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL.with(OccurrenceType::Decided));
    run.init().unwrap();
    run.advance_to(secs(250)).unwrap();
    let decided: Vec<_> = run.take_decisions().into_iter().filter(|made| made.by == DecidedBy::ProcessTimeCode).collect();
    assert_eq!(decided.len(), 2, "{decided:?}");
    for made in decided {
        assert_eq!((made.object, made.line, made.answer), (mill, None, Answer::Time(secs(u64::from(made.mu)))));
    }
}

#[test]
fn reset_and_a_copy_taken_in_work_give_the_same_again() {
    let code = Code::by_id();
    let (model, _) = line(&code);
    let (mut first, init) = start(&model);
    let before = first.advance_to(secs(503)).unwrap();
    let mut copy = first.clone();
    let rest = first.advance_to(secs(1500)).unwrap();
    assert_eq!(copy.advance_to(secs(1500)).unwrap(), rest);
    assert_eq!(copy.state(), first.state());
    first.reset();
    let mut again = first.init().unwrap();
    again.extend(first.advance_to(secs(1500)).unwrap());
    let whole: Vec<_> = init.into_iter().chain(before).chain(rest).collect();
    assert_eq!(again, whole);
}

#[test]
#[should_panic(expected = "isn't a Station")]
fn only_a_station_has_a_process_time() {
    let mut model = ModelDescription::new();
    let buffer = model.add_buffer(Capacity::Unlimited);
    model.set_object_hooks(buffer, by_code());
}
