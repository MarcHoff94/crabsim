//! Stopping user code at lines of its sources (spec issue 156, PR 3c-2): breakpoints, stepping,
//! the call stack and variables, ending a call, and a debugged run going exactly as it would.

use crabsim::hooks::{HookCall, ObjectHooks};
use crabsim::random_numbers::Distribution;
use crabsim::{FailureProfile, HookRun, ModelDescription, RunError, SimTime, SimulationRun};
use crabsim_code::debug::{Debugger, Debugging, LineStop, Resume};
use crabsim_code::{Code, Library, Options};
use serde_json::json;
use std::sync::{Arc, Mutex, OnceLock};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn routing_debug() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| std::fs::read(crabsim_code::testing::routing_debug()).unwrap())
}

/// Source → Fork → Left, Right → Drain, the Fork sending every third MU left in code.
fn every_third(library: Library) -> (ModelDescription, u32) {
    let never = || FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0);
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let fork = model.add_station(secs(5), never());
    let left = model.add_station(secs(20), never());
    let right = model.add_station(secs(12), never());
    let drain = model.add_drain();
    for (id, name) in [(source, "Source"), (fork, "Fork"), (left, "Left"), (right, "Right"), (drain, "Drain")] {
        model.set_name(id, name);
    }
    model.connect(source, fork);
    model.connect(fork, left);
    model.connect(fork, right);
    model.connect(left, drain);
    model.connect(right, drain);
    let names = |name: &str| (0..model.object_count()).find(|&id| model.name(id) == Some(name));
    let binding = library.bind("routing.every_nth", json!({"n": 3, "left": "Left", "right": "Right"}).as_object().unwrap(), &names).unwrap();
    let options = Options { fuel_per_call: 1_000_000_000, keep_log: 100, ..Options::default() };
    let code = Code::new(Arc::new(library), vec![binding], &model, options).unwrap();
    model.set_hooks(Box::new(code));
    model.set_object_hooks(fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    (model, fork)
}

fn debug_library() -> Library {
    let mut library = Library::new();
    library.load_wasm("routing", routing_debug()).unwrap();
    library.for_debugging(&|_| None).unwrap()
}

/// A debugger answering from a list, noting each stop.
struct Scripted {
    answers: Mutex<Vec<Resume>>,
    stops: Arc<Mutex<Vec<LineStop>>>,
}

impl Debugger for Scripted {
    fn stopped(&self, stop: LineStop, _: &Debugging, _: &HookCall, run: &mut HookRun<'_>) -> Resume {
        assert!(run.simulation().time() > SimTime::ZERO);
        self.stops.lock().unwrap().push(stop);
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() { Resume::Continue } else { answers.remove(0) }
    }
}

/// A run of the model whose code stops as `debugging` says, with what stopped it.
fn debugged(answers: Vec<Resume>, set: impl FnOnce(&Debugging)) -> (SimulationRun, Arc<Mutex<Vec<LineStop>>>) {
    let library = debug_library();
    let stops = Arc::new(Mutex::new(Vec::new()));
    let debugging = Debugging::new(&library, Box::new(Scripted { answers: Mutex::new(answers), stops: stops.clone() }));
    set(&debugging);
    let (model, _) = every_third(library);
    let mut run = model.build(0);
    run.hooks_mut().and_then(|hooks| hooks.as_any_mut()).and_then(|any| any.downcast_mut::<Code>()).unwrap().debug_with(debugging);
    (run, stops)
}

/// The line of `every_nth` choosing the successor.
fn answer_line() -> u32 {
    let source = std::fs::read_to_string(crabsim_code::testing::repository().join("code-examples/routing/src/lib.rs")).unwrap();
    source.lines().position(|line| line.contains("Answer::Successor(if count % n == 0")).unwrap() as u32 + 1
}

#[test]
fn a_module_built_with_debug_information_names_its_files_and_lines() {
    let library = debug_library();
    let debugging = Debugging::new(&library, Box::new(Scripted { answers: Mutex::new(Vec::new()), stops: Arc::default() }));
    assert_eq!(debugging.modules(), ["routing"]);
    assert_eq!(debugging.files("routing"), ["src/lib.rs"]);
    let line = debugging.code_line("routing", "lib.rs", answer_line()).unwrap();
    assert_eq!((line.file.as_str(), line.line), ("src/lib.rs", answer_line()));
    // A line without code moves to the next with some: the comment above the function.
    let moved = debugging.code_line("routing", "src/lib.rs", answer_line() - 7).unwrap();
    assert!(moved.line > answer_line() - 7);
    assert!(debugging.code_line("routing", "src/main.rs", 3).unwrap_err().contains("has no source file `src/main.rs`"));
    let mut release = Library::new();
    release.load_wasm("routing", common_routing()).unwrap();
    let release = release.for_debugging(&|_| None).unwrap();
    let without = Debugging::new(&release, Box::new(Scripted { answers: Mutex::new(Vec::new()), stops: Arc::default() }));
    assert!(without.modules().is_empty(), "a release build carries no debug information");
    assert!(!Library::has_debug_information(common_routing()));
    assert!(Library::has_debug_information(routing_debug()));
}

fn common_routing() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| std::fs::read(crabsim_code::testing::routing()).unwrap())
}

#[test]
fn a_breakpoint_stops_every_call_at_its_line_with_the_stack_and_variables() {
    let (mut run, stops) = debugged(Vec::new(), |debugging| {
        let line = debugging.code_line("routing", "src/lib.rs", answer_line()).unwrap();
        debugging.set_lines(&[("routing".to_string(), line)]);
    });
    run.init().unwrap();
    run.advance_to(secs(60)).unwrap();
    let stops = stops.lock().unwrap();
    assert_eq!(stops.len(), 5, "one stop for each MU the Fork passed on in a minute");
    let first = &stops[0];
    assert_eq!((first.module.as_str(), first.file.as_str(), first.line), ("routing", "src/lib.rs", answer_line()));
    let own: Vec<&str> = first.frames.iter().filter(|frame| frame.own).map(|frame| frame.function.as_str()).collect();
    assert!(own[0].contains("every_nth"), "{:?}", first.frames);
    assert!(first.variables.contains(&"n: i64 = 3".to_string()), "{:?}", first.variables);
    assert!(first.variables.contains(&"left: Object = Left".to_string()), "{:?}", first.variables);
    assert!(first.variables.contains(&"right: Object = Right".to_string()), "{:?}", first.variables);
    assert!(first.variables.contains(&"count: i64 = 1".to_string()), "{:?}", first.variables);
    assert!(stops[2].variables.contains(&"count: i64 = 3".to_string()), "{:?}", stops[2].variables);
}

#[test]
fn a_debugged_run_goes_exactly_as_one_without() {
    let (mut debugged, stops) = debugged(Vec::new(), |debugging| {
        let line = debugging.code_line("routing", "src/lib.rs", answer_line()).unwrap();
        debugging.set_lines(&[("routing".to_string(), line)]);
    });
    let mut library = Library::new();
    library.load_wasm("routing", common_routing()).unwrap();
    let (model, _) = every_third(library);
    let mut plain = model.build(0);
    debugged.init().unwrap();
    plain.init().unwrap();
    debugged.advance_to(secs(3600)).unwrap();
    plain.advance_to(secs(3600)).unwrap();
    assert!(stops.lock().unwrap().len() > 300);
    let mus_in = |run: &SimulationRun| run.state().objects.iter().map(|object| object.statistics.mus_in).collect::<Vec<_>>();
    assert_eq!(mus_in(&debugged), mus_in(&plain));
}

#[test]
fn stepping_goes_to_the_next_line_over_or_into_what_it_calls() {
    let start = answer_line() - 4;
    let (mut run, stops) = debugged(vec![Resume::Step { into: false }, Resume::Step { into: false }, Resume::Continue], |debugging| {
        let line = debugging.code_line("routing", "src/lib.rs", start).unwrap();
        debugging.set_lines(&[("routing".to_string(), line)]);
    });
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    let lines: Vec<u32> = stops.lock().unwrap().iter().map(|stop| stop.line).collect();
    assert_eq!(lines[0], start);
    assert!(lines[1] > start, "stepping over the closure: {lines:?}");
    let (mut run, stops) = debugged(vec![Resume::Step { into: true }, Resume::Step { into: true }, Resume::Continue], |debugging| {
        let line = debugging.code_line("routing", "src/lib.rs", start).unwrap();
        debugging.set_lines(&[("routing".to_string(), line)]);
    });
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    let stops = stops.lock().unwrap();
    // Into the closure, which begins on the same line, then its first statement.
    assert_eq!(stops[1].line, start);
    assert!(stops[1].frames.iter().filter(|frame| frame.own).count() > stops[0].frames.iter().filter(|frame| frame.own).count());
    assert_eq!(stops[2].line, start + 1);
}

#[test]
fn a_step_into_the_next_call_stops_at_its_first_line() {
    let (mut run, stops) = debugged(vec![Resume::Continue], |debugging| debugging.step_into_next_call());
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    let stops = stops.lock().unwrap();
    assert_eq!(stops.len(), 1);
    assert!(stops[0].line < answer_line() && stops[0].line > answer_line() - 8, "{}", stops[0].line);
}

#[test]
fn ending_a_stopped_call_fails_it() {
    let (mut run, _) = debugged(vec![Resume::Abort], |debugging| debugging.step_into_next_call());
    run.init().unwrap();
    let failure = run.advance_to(secs(15)).unwrap_err();
    assert!(matches!(failure.error, RunError::Hook(_)));
    assert!(failure.error.to_string().contains("stopped by the debugger"), "{}", failure.error);
}
