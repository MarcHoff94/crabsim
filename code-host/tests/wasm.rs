//! Code modules run in a simulation run: the example module's hooks as WebAssembly and natively,
//! the sandbox's caps, a module that doesn't fit, and checkpoints and Reset with state kept in
//! code.

mod common;

use crabsim::hooks::{Hook, Lifecycle, ObjectHooks};
use crabsim::random_numbers::Distribution;
use crabsim::{FailureProfile, ModelDescription, Occurrence, OccurrenceKind, Recording, RunError, SimTime, SimulationRun};
use crabsim::Type;
use crabsim_code::{Code, Gives, Library, LogLine, Options, Signature};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn never_fails() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

/// Source → Fork → Left, Right → Drain, with names.
struct Fork {
    model: ModelDescription,
    fork: u32,
    left: u32,
    right: u32,
    drain: u32,
}

fn fork_model() -> Fork {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let fork = model.add_station(secs(5), never_fails());
    let left = model.add_station(secs(20), never_fails());
    let right = model.add_station(secs(12), never_fails());
    let drain = model.add_drain();
    for (id, name) in [(source, "Source"), (fork, "Fork"), (left, "Left"), (right, "Right"), (drain, "Drain")] {
        model.set_name(id, name);
    }
    model.connect(source, fork);
    model.connect(fork, left);
    model.connect(fork, right);
    model.connect(left, drain);
    model.connect(right, drain);
    Fork { model, fork, left, right, drain }
}

fn names(model: &ModelDescription) -> impl Fn(&str) -> Option<u32> + '_ {
    move |name| (0..model.object_count()).find(|&id| model.name(id) == Some(name))
}

fn library_with(name: &str, bytes: &[u8]) -> Library {
    let mut library = Library::new();
    library.load_wasm(name, bytes).unwrap();
    library
}

/// Gives the model code: the functions with their values, the n-th being hook function n.
fn give_code(model: &mut ModelDescription, library: Library, functions: &[(&str, serde_json::Value)], options: Options) {
    let bindings = functions
        .iter()
        .map(|(function, with)| library.bind(function, with.as_object().unwrap(), &names(model)).unwrap_or_else(|problems| panic!("{problems:?}")))
        .collect();
    let code = Code::new(Arc::new(library), bindings, model, options).unwrap();
    model.set_hooks(Box::new(code));
}

fn mus_in(run: &SimulationRun, id: u32) -> u64 {
    run.state().objects[id as usize].statistics.mus_in
}

fn every_third(library: Library) -> Fork {
    let mut fork = fork_model();
    give_code(&mut fork.model, library, &[("routing.every_nth", json!({"n": 3, "left": "Left", "right": "Right"}))], Options::default());
    fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    fork
}

fn moves_to(occurrences: &[Occurrence], from: u32) -> Vec<u32> {
    occurrences
        .iter()
        .filter_map(|occurrence| match occurrence.kind {
            OccurrenceKind::MuMoved { from: moved_from, to, .. } if moved_from == from => Some(to),
            _ => None,
        })
        .collect()
}

#[test]
fn a_module_declares_its_functions_and_parameters() {
    let library = library_with("routing", common::routing());
    let module = library.module("routing").unwrap();
    let declared: Vec<String> = module.functions().iter().map(ToString::to_string).collect();
    assert_eq!(Library::declared_functions(common::routing()).as_deref(), Ok(module.functions()), "read without compiling it");
    assert_eq!(declared, ["cycle()", "every_nth(n: Int, left: Object, right: Object)", "own_time()", "pass()", "random_exit()", "report(drain: Object, every: Time)", "shortest_queue()", "watch(change: Change<Bool>)", "with_setup(setup: Time)"]);
    assert_eq!(module.hash().len(), 64, "a SHA-256 in hex");
}

#[test]
fn a_distribution_in_webassembly_sends_every_third_mu_left() {
    let fork = every_third(library_with("routing", common::routing()));
    let mut run = fork.model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(3600)).unwrap());
    let sent = moves_to(&occurrences, fork.fork);
    assert!(sent.len() > 300);
    for (n, to) in sent.iter().enumerate() {
        assert_eq!(*to, if (n + 1) % 3 == 0 { fork.left } else { fork.right }, "MU {} out of the fork", n + 1);
    }
}

#[test]
fn the_same_functions_natively_give_the_same_occurrences() {
    let run_with = |library: Library| {
        let fork = every_third(library);
        let mut run = fork.model.build(7);
        run.set_recording(Recording::ALL);
        let mut occurrences = run.init().unwrap();
        occurrences.extend(run.advance_to(secs(7200)).unwrap());
        (occurrences, run.state())
    };
    let mut native = Library::new();
    native.add_native(crabsim_guest::native_module!("routing", [routing::every_nth, routing::shortest_queue, routing::random_exit, routing::report, routing::pass, routing::cycle])).unwrap();
    let (wasm_occurrences, wasm_state) = run_with(library_with("routing", common::routing()));
    let (native_occurrences, native_state) = run_with(native);
    assert_eq!(wasm_occurrences, native_occurrences);
    assert_eq!(wasm_state, native_state);
}

#[test]
fn a_checkpoint_carries_the_modules_memory_and_reset_clears_it() {
    let fork = every_third(library_with("routing", common::routing()));
    let mut run = fork.model.build(0);
    run.set_recording(Recording::ALL);
    run.init().unwrap();
    run.advance_to(secs(1010)).unwrap();
    // 100 MUs have left the fork, so its count is part way between two sent left: a copy that
    // started counting afresh would send the next MUs elsewhere.
    let mut checkpoint = run.clone();
    let ahead = run.advance_to(secs(5000)).unwrap();
    let again = checkpoint.advance_to(secs(5000)).unwrap();
    assert_eq!(ahead, again);
    // Reset clears the count, so a run after Reset is a fresh run.
    let fresh = {
        let mut fresh = fork.model.build(0);
        fresh.set_recording(Recording::ALL);
        let mut occurrences = fresh.init().unwrap();
        occurrences.extend(fresh.advance_to(secs(5000)).unwrap());
        occurrences
    };
    run.reset();
    let mut after_reset = run.init().unwrap();
    after_reset.extend(run.advance_to(secs(5000)).unwrap());
    assert_eq!(after_reset, fresh);
}

#[test]
fn shortest_queue_reads_the_successors_contents() {
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("routing", common::routing()), &[("routing.shortest_queue", json!({}))], Options::default());
    fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.set_process_time(fork.left, secs(100)).unwrap();
    run.set_process_time(fork.right, secs(8)).unwrap();
    run.init().unwrap();
    run.advance_to(secs(3600)).unwrap();
    // Left is mostly busy, so the empty Right gets most, and Left one whenever both are empty,
    // as the first of them.
    assert!(mus_in(&run, fork.right) > 5 * mus_in(&run, fork.left), "{} right, {} left", mus_in(&run, fork.right), mus_in(&run, fork.left));
    assert!(mus_in(&run, fork.left) > 0);
}

/// The decision record (ADR 0030) of a distribution in code: what the code read through crabsim,
/// each MU held of the successors it compared, and its answer, the same natively.
#[test]
fn a_distributions_decision_records_what_its_code_read() {
    use crabsim::figures::Figure;
    use crabsim::rules::RuleScope;
    use crabsim::{Answer, DecidedBy, OccurrenceType, Readout};
    let decided = |library: Library| {
        let mut fork = fork_model();
        give_code(&mut fork.model, library, &[("routing.shortest_queue", json!({}))], Options::default());
        fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
        let mut run = fork.model.build(0);
        run.set_recording(Recording::only(&[OccurrenceType::Decided]));
        run.init().unwrap();
        let occurrences = run.advance_to(secs(30)).unwrap();
        // The Source's own round robin is recorded too (spec issue 253): only code's are asked about.
        let made = crabsim::decisions::made(&occurrences, &run.take_decisions()).into_iter().filter(|made| made.decision.by == DecidedBy::Code).collect::<Vec<_>>();
        (fork, made)
    };
    let (fork, made) = decided(library_with("routing", common::routing()));
    // At 15 s the first MU finds both empty; at 25 s Left, working 20 s, holds it.
    let read = |left: f64| {
        vec![
            crabsim::Read { line: None, what: Readout::Figure { object: fork.left, figure: Figure::Mus, scope: RuleScope::Now, value: Some(left) } },
            crabsim::Read { line: None, what: Readout::Figure { object: fork.right, figure: Figure::Mus, scope: RuleScope::Now, value: Some(0.0) } },
        ]
    };
    assert_eq!(made.len(), 2, "{made:?}");
    assert_eq!((made[0].decision.by, &made[0].decision.read, &made[0].decision.answer), (DecidedBy::Code, &read(0.0), &Answer::Successor(fork.left)));
    assert_eq!((&made[1].decision.read, &made[1].decision.answer), (&read(1.0), &Answer::Successor(fork.right)));

    let mut native = Library::new();
    native.add_native(crabsim_guest::native_module!("routing", [routing::every_nth, routing::shortest_queue, routing::random_exit, routing::report, routing::pass, routing::cycle])).unwrap();
    assert_eq!(decided(native).1, made, "natively the same");
}

#[test]
fn random_numbers_from_code_follow_the_seed() {
    let run_with = |seed: u64| {
        let mut fork = fork_model();
        give_code(&mut fork.model, library_with("routing", common::routing()), &[("routing.random_exit", json!({}))], Options::default());
        fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
        let mut run = fork.model.build(seed);
        run.set_recording(Recording::ALL);
        let mut occurrences = run.init().unwrap();
        occurrences.extend(run.advance_to(secs(3600)).unwrap());
        moves_to(&occurrences, fork.fork)
    };
    assert_eq!(run_with(3), run_with(3));
    assert_ne!(run_with(3), run_with(4));
}

#[test]
fn a_timer_logs_every_hour_with_the_time_and_function() {
    let lines: Arc<Mutex<Vec<LogLine>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.clone()))), ..Options::default() };
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("routing", common::routing()), &[("routing.report", json!({"drain": "Drain", "every": "1:00:00"}))], options);
    fork.model.set_lifecycle_hook(Lifecycle::AfterInit, Some(0));
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(3 * 3600)).unwrap();
    let lines = lines.lock().unwrap();
    let times: Vec<SimTime> = lines.iter().map(|line| line.time).collect();
    assert_eq!(times, [secs(0), secs(3600), secs(7200), secs(10800)]);
    assert_eq!(lines[0].function, "routing.report");
    assert_eq!(lines[0].message, "Drain has taken 0 MUs");
    assert_eq!(lines[3].message, format!("Drain has taken {} MUs", mus_in(&run, fork.drain)));
}

fn fails_with(function: &str, with: serde_json::Value, options: Options) -> String {
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("faults", common::faults()), &[(function, with)], options);
    fork.model.set_object_hooks(fork.fork, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    match run.advance_to(secs(100)).unwrap_err().error {
        error @ RunError::Hook(_) => error.to_string(),
        other => panic!("not a hook's failure: {other:?}"),
    }
}

#[test]
fn a_call_that_never_ends_runs_out_of_fuel() {
    let message = fails_with("faults.spin", json!({}), Options { fuel_per_call: 1_000_000, ..Options::default() });
    assert!(message.contains("faults.spin: ran out of fuel: a call may run 1000000 instructions"), "{message}");
    assert!(message.contains("object 1"), "names the object: {message}");
}

#[test]
fn code_that_takes_too_much_memory_is_stopped() {
    let message = fails_with("faults.hog", json!({"megabytes": 8}), Options { memory_limit: 16 << 20, ..Options::default() });
    assert!(message.contains("faults.hog: "), "{message}");
    assert!(message.contains("memory"), "{message}");
}

#[test]
fn a_panic_ends_the_run_with_its_message() {
    let message = fails_with("faults.boom", json!({"message": "no partner for this MU"}), Options::default());
    assert!(message.contains("faults.boom: panicked: no partner for this MU"), "{message}");
    assert!(message.contains("for MU 1"), "names the MU: {message}");
}

#[test]
fn an_answer_that_is_no_successor_ends_the_run() {
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.nonsense", json!({}))], Options::default());
    fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    let error = run.advance_to(secs(100)).unwrap_err().error;
    assert!(error.to_string().contains("9999"), "{error}");
}

#[test]
fn an_action_refused_tells_the_code_why() {
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), ..Options::default() };
    let mut fork = fork_model();
    // Every MU entering Left is sent to the Drain, which takes it, and from the Drain the MU is
    // gone.
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.send", json!({"to": "Drain"}))], options);
    fork.model.set_object_hooks(fork.left, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    fork.model.set_object_hooks(fork.drain, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(200)).unwrap();
    let lines = lines.lock().unwrap();
    assert!(lines.iter().any(|line| line.starts_with("moved MU ") && line.ends_with(" to Drain")), "{lines:?}");
    assert!(lines.iter().any(|line| line.starts_with("refused: ")), "the Drain's own hook can't move the MU: {lines:?}");
    let left = &run.state().objects[fork.left as usize];
    assert!(left.contents.is_empty() && left.statistics.mus_in > 0, "every MU that came into Left was moved on at once");
    assert_eq!(run.state().objects[fork.drain as usize].statistics.mus_in, left.statistics.mus_in + run.state().objects[fork.right as usize].statistics.mus_out);
}

#[test]
fn the_hook_before_reset_may_not_act_and_state_goes_at_reset() {
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), ..Options::default() };
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.count", json!({}))], options);
    for moment in Lifecycle::ALL {
        fork.model.set_lifecycle_hook(moment, Some(0));
    }
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.reset();
    run.init().unwrap();
    // Before and after Init, then before Reset with the count still there, then after Reset
    // counting afresh.
    assert_eq!(*lines.lock().unwrap(), ["call 1", "call 2", "call 3", "call 1", "call 2", "call 3"]);
}

#[test]
fn an_observers_call_reaches_the_module_with_the_old_and_new_value_as_its_change_type_reads_them() {
    use crabsim::rules::StateName;
    use crabsim::{EventType, Observed, Observer, Row};
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), ..Options::default() };
    let mut fork = fork_model();
    let functions = [("faults.seen_int", json!({})), ("faults.seen_state", json!({"tag": "whole"})), ("faults.seen_bool", json!({})), ("faults.seen_time", json!({}))];
    give_code(&mut fork.model, library_with("faults", common::faults()), &functions, options);
    let rows = [(Observed::Mus, 0), (Observed::State, 1), (Observed::Is(StateName::Failed), 2), (Observed::ProcessTime, 3)];
    let observer = fork.model.add_observer(Observer::new(rows.map(|(attribute, function)| Row { attribute, function })));
    fork.model.set_object_hooks(fork.left, ObjectHooks { on_change: Some(observer), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.schedule_event(secs(40), EventType::StopOn, fork.left).unwrap();
    run.schedule_event(secs(50), EventType::StopOff, fork.left).unwrap();
    run.advance_to(secs(45)).unwrap();
    run.set_process_time(fork.left, secs(7)).unwrap();
    run.advance_to(secs(55)).unwrap();
    let lines = lines.lock().unwrap();
    assert_eq!(lines.first().map(String::as_str), Some("whole"), "a parameter after the change keeps its value: {lines:?}");
    assert!(lines.contains(&"Left Mus 0 1 None".to_string()), "{lines:?}");
    assert!(lines.iter().any(|line| line.starts_with("Left State ") && line.ends_with(" Failed None")), "{lines:?}");
    assert!(lines.contains(&"Left Is(Failed) false true None".to_string()), "{lines:?}");
    assert!(lines.contains(&"Left Is(Failed) true false None".to_string()), "{lines:?}");
    assert!(lines.iter().any(|line| line.starts_with("Left ProcessTime Time(") && line.ends_with("Time(7000) None")), "{lines:?}");
}

#[test]
fn a_change_is_declared_with_its_type_and_given_by_the_call_not_the_model() {
    let library = library_with("faults", common::faults());
    let seen = library.module("faults").unwrap().function("seen_state").unwrap();
    assert_eq!(seen.to_string(), "seen_state(change: Change<State>, tag: String)");
    assert_eq!(seen.observes(), Some(&crabsim::Type::state()));
    assert_eq!(library.module("faults").unwrap().function("count").unwrap().observes(), None);
    let model = fork_model().model;
    let problems = library.bind("faults.seen_state", json!({"tag": "x", "change": 1}).as_object().unwrap(), &names(&model)).unwrap_err();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.contains("is the change it observes, which the call gives"), "{problems:?}");
    let message = Signature::parse("two(a:change<bool>,b:change<int>)").unwrap_err();
    assert!(message.contains("takes two changes"), "{message}");
}

#[test]
fn a_parameter_declared_before_the_shared_types_is_read_as_its_type_now() {
    // As modules built before ADR 0044 declare them: `Text` is `String` now, in any case.
    let before = Signature::parse("sort(n:Int,every:time,to:Object,quality:Change<Text>,tag:Text,)").unwrap();
    let now = Signature::parse("sort(n:Int,every:Time,to:Object,quality:Change<String>,tag:String,)").unwrap();
    assert_eq!(before, now);
    assert_eq!(before.to_string(), "sort(n: Int, every: Time, to: Object, quality: Change<String>, tag: String)");
    assert_eq!(before.observes(), Some(&crabsim::Type::String));
}

#[test]
fn a_type_a_parameter_cant_have_yet_is_refused_by_name() {
    for ty in ["Class", "Function", "List<Int>", "Table", "State", "Object<Station>", "Colour", "Change<Colour>", "Change<Int"] {
        let message = Signature::parse(&format!("f(x:{ty})")).unwrap_err();
        assert_eq!(
            message,
            format!("parameter `x` of `f` has type `{ty}`, which isn't Int, Float, Bool, Time, Length, Speed, Share, Angle, Object, String or a Change of one of them or of State")
        );
    }
}

#[test]
fn a_function_declares_what_it_gives_back() {
    let given = |module: &str, bytes: &[u8]| {
        let library = library_with(module, bytes);
        library.module(module).unwrap().functions().iter().map(|function| (function.name.clone(), function.gives.clone())).collect::<std::collections::BTreeMap<_, _>>()
    };
    let routing = given("routing", common::routing());
    assert_eq!(routing["every_nth"], Gives::Answer);
    assert_eq!(routing["with_setup"], Gives::Value(Type::Time));
    assert_eq!(routing["watch"], Gives::Nothing);
    assert_eq!(routing["report"], Gives::Nothing, "a result gives what it holds");
    let faults = given("faults", common::faults());
    assert_eq!((&faults["a_share"], &faults["a_time_or_not"]), (&Gives::Value(Type::Share), &Gives::Value(Type::Time)));
    assert_eq!(faults["a_share"].value(), Some(&Type::Share));
    let words = [Gives::Unknown, Gives::Nothing, Gives::Answer, Gives::Value(Type::Time)].map(|gives| gives.to_string());
    assert_eq!(words, ["unknown", "nothing", "Answer", "Time"]);
    for gives in ["String", "State", "List<Int>", "Colour", ""] {
        let message = Signature::parse(&format!("f(x:Int)->{gives}")).unwrap_err();
        assert!(message.contains(&format!("`f(x:Int)` gives back `{gives}`, which isn't")), "{message}");
    }
}

#[test]
fn a_module_built_before_an_addition_loads_and_says_so() {
    let module = |version: &str| format!(r#"(module (@custom "crabsim-functions" "{version}|f()\n") (memory (export "memory") 1) (func (export "crabsim:f") (param i32 i32 i32 i32) (result i32) i32.const -1))"#);
    for (version, addition) in [("1", 0), ("1.1", 1), ("1.2", 2), ("1.5", 5)] {
        let bytes = wat::parse_str(module(version)).unwrap();
        assert_eq!(Library::addition_of(&bytes), Some(addition), "read without compiling it");
        let library = library_with("old", &bytes);
        let old = library.module("old").unwrap();
        assert_eq!((old.addition(), old.addition() < crabsim_code::GIVES_ADDITION), (addition, addition < 3));
        assert_eq!(old.function("f").unwrap().gives, Gives::Unknown);
    }
    assert_eq!(Library::addition_of(&wat::parse_str(module("1.9")).unwrap()), Some(9));
    for other in [wat::parse_str(module("2.1")).unwrap(), wat::parse_str("(module)").unwrap(), b"not a module".to_vec()] {
        assert_eq!(Library::addition_of(&other), None);
    }
    let message = Library::new().load_wasm("new", &wat::parse_str(module("1.9")).unwrap()).unwrap_err();
    assert!(message.contains("interface version 1.9, and this crabsim offers version 1.6"), "{message}");
}

#[test]
fn a_module_built_before_functions_declared_what_they_give_back_runs_as_it_did() {
    // A distribution answering its first successor, as a module of addition 2 declares it.
    let old = r#"(module (@custom "crabsim-functions" "1.2|first()\n") (memory (export "memory") 1) (func (export "crabsim:first") (param i32 i32 i32 i32) (result i32) i32.const 2))"#;
    let mut fork = fork_model();
    assert_eq!(fork.left, 2);
    give_code(&mut fork.model, library_with("old", &wat::parse_str(old).unwrap()), &[("old.first", json!({}))], Options::default());
    fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(1000)).unwrap();
    assert!(mus_in(&run, fork.left) > 10 && mus_in(&run, fork.right) == 0);
}

/// The Fork's process time by `function`, with its parameters, and the log's lines.
fn timed_by(library: Library, function: &str, with: serde_json::Value) -> (Fork, Arc<Mutex<Vec<String>>>) {
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), ..Options::default() };
    let mut fork = fork_model();
    give_code(&mut fork.model, library, &[(function, with)], options);
    fork.model.set_object_hooks(fork.fork, ObjectHooks { process_time: Some(0), ..ObjectHooks::default() });
    (fork, lines)
}

#[test]
fn a_process_time_by_code_in_webassembly_and_natively_is_the_same() {
    let occurrences = |library: Library, function: &str, with: serde_json::Value| {
        let (mut fork, _) = timed_by(library, function, with);
        // Two classes in turn, so every MU is set up for but the first.
        let other = fork.model.add_separate_mu_kind(crabsim::MuKind::default(), Vec::new());
        let second = fork.model.add_source(secs(10));
        fork.model.set_mu_kind(second, other);
        fork.model.connect(second, fork.fork);
        let mut run = fork.model.build(0);
        run.set_recording(Recording::ALL);
        let mut occurrences = run.init().unwrap();
        occurrences.extend(run.advance_to(secs(600)).unwrap());
        (occurrences, fork.fork)
    };
    let native = || {
        let mut native = Library::new();
        native.add_native(crabsim_guest::native_module!("routing", [routing::with_setup, routing::own_time])).unwrap();
        native
    };
    let wasm = || library_with("routing", common::routing());
    let setup = json!({"setup": "00:00:02"});
    let (given, fork) = occurrences(wasm(), "routing.with_setup", setup.clone());
    assert_eq!(given, occurrences(native(), "routing.with_setup", setup).0);
    // Work begins with the Station's own time, and again at the same instant with the time given.
    let mut worked = std::collections::BTreeMap::new();
    for occurrence in &given {
        if let OccurrenceKind::WorkStarted { mu_id, at, duration } = occurrence.kind
            && at == fork
        {
            worked.insert(occurrence.time, (mu_id, duration));
        }
    }
    let times: Vec<u64> = worked.values().map(|(_, duration)| duration.as_secs()).collect();
    assert_eq!(times[..4], [5, 7, 7, 7], "{times:?}");
    assert_eq!(occurrences(wasm(), "routing.own_time", json!({})).0, occurrences(native(), "routing.own_time", json!({})).0);
}

#[test]
fn a_measure_reaches_code_in_its_unit() {
    let measures = json!({"length": 12, "speed": 0.5, "share": 0.25, "angle": 90});
    let (fork, lines) = timed_by(library_with("faults", common::faults()), "faults.by_measures", measures);
    let mut run = fork.model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(15)).unwrap());
    assert_eq!(*lines.lock().unwrap(), ["Length(12.0) Speed(0.5) Share(0.25) Angle(90.0)"]);
    let last = occurrences.iter().rev().find_map(|o| match o.kind {
        OccurrenceKind::WorkStarted { duration, .. } => Some(duration),
        _ => None,
    });
    assert_eq!(last, Some(secs(6)));
    let library = library_with("faults", common::faults());
    let problems = library.bind("faults.by_measures", json!({"length": "far", "speed": 1, "share": 1, "angle": 1}).as_object().unwrap(), &names(&fork.model)).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].message.contains("a length in metres"), "{problems:?}");
}

#[test]
fn a_function_that_gives_back_the_wrong_thing_ends_the_run_saying_so() {
    let ends = |function: &str, with: serde_json::Value| {
        let (fork, _) = timed_by(library_with("faults", common::faults()), function, with);
        let mut run = fork.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(200)).unwrap_err().to_string()
    };
    for (function, why) in [
        ("faults.count", "it gave back no Time, which a process time needs"),
        ("faults.a_share", "it gave back no Time, which a process time needs"),
        ("faults.nonsense", "it gave back no Time, which a process time needs"),
        ("faults.minus_a_second", "a process time can't be negative: -1000 ms"),
    ] {
        let message = ends(function, json!({}));
        assert!(message.contains(function) && message.contains(why), "{function}: {message}");
    }
    let message = ends("faults.a_time_or_not", json!({"limit": "5s"}));
    assert!(message.contains("no more MUs") && message.contains("for MU 3"), "{message}");

    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.minus_a_second", json!({}))], Options::default());
    fork.model.set_object_hooks(fork.fork, ObjectHooks { distribution: Some(0), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    let message = run.advance_to(secs(200)).unwrap_err().to_string();
    assert!(message.contains("it gave back a value, and a distribution needs an Answer"), "{message}");
}

#[test]
fn code_reads_and_sets_attributes_as_their_types() {
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let attributes = ["setup", "reach", "colour", "open", "next", "weight"];
    let options = Options {
        log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))),
        attributes: attributes.map(String::from).to_vec(),
        ..Options::default()
    };
    let mut fork = fork_model();
    let kind = fork.model.add_separate_mu_kind(crabsim::MuKind::default(), Vec::new());
    fork.model.declare_attribute(kind, 5, 3.0);
    fork.model.declare_attribute(kind, 2, 1.0);
    fork.model.set_mu_kind(0, kind);
    fork.model.set_texts(vec![String::new(), "red".to_string()]);
    // setup 4 s, reach 1.5 m, colour red, open, next Left.
    fork.model.set_object_attributes(fork.fork, vec![(0, 4000.0), (1, 1.5), (2, 1.0), (3, 1.0), (4, f64::from(fork.left))]);
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.own_attributes", json!({})), ("faults.mus_attributes", json!({}))], options);
    fork.model.set_object_hooks(fork.fork, ObjectHooks { on_entry: Some(Hook::new(0)), on_exit: Some(Hook::new(1)), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(20)).unwrap();
    let lines = lines.lock().unwrap();
    assert_eq!(
        lines[..6],
        [
            r#"Some(Time(4000)) Some(Length(1.5)) Some("red") Some(true) Some("Left")"#,
            "None None",
            "refused: object 1 has no attribute 5 of its own",
            "refused: the model has no attribute named nothing",
            r#"Some(3) Some("red")"#,
            r#"Some(7) Some("green")"#,
        ]
    );
    assert_eq!(lines[6], r#"Some(Time(5000)) Some(Length(3.0)) Some("red!") Some(false) Some("Fork")"#, "as the first call left them");
    assert_eq!(run.state().added_texts, ["red!", "green", "red!!"]);
}

#[test]
fn an_observers_change_of_a_measure_or_an_object_reaches_code() {
    use crabsim::{Observed, Observer, Row};
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options {
        log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))),
        attributes: vec!["reach".to_string(), "next".to_string()],
        ..Options::default()
    };
    let mut fork = fork_model();
    fork.model.set_object_attributes(fork.fork, vec![(0, 1.5), (1, f64::from(fork.left))]);
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.seen_length", json!({})), ("faults.seen_object", json!({}))], options);
    let observer = fork.model.add_observer(Observer::new([0, 1].map(|n| Row { attribute: Observed::Attribute(n as u16), function: n })));
    fork.model.set_object_hooks(fork.fork, ObjectHooks { on_change: Some(observer), ..ObjectHooks::default() });
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.set_object_value(fork.fork, 0, 2.5.into()).unwrap();
    run.set_object_value(fork.fork, 1, f64::from(fork.right).into()).unwrap();
    run.advance_to(secs(1)).unwrap();
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("Fork Attribute(") && lines[0].ends_with(" Length(1.5) Length(2.5) None"), "{lines:?}");
    assert!(lines[1].ends_with(" Object(2) Object(3) None"), "{lines:?}");
}

// Modules that don't fit, written by hand.

fn refused(wat: &str) -> String {
    let bytes = wat::parse_str(wat).unwrap();
    Library::new().load_wasm("bad", &bytes).unwrap_err()
}

const DECLARES_F: &str = r#"(@custom "crabsim-functions" "1|f()\n")"#;

#[test]
fn a_module_of_another_interface_version_is_refused() {
    let message = refused(r#"(module (@custom "crabsim-functions" "2|f()\n") (memory (export "memory") 1) (func (export "crabsim:f") (param i32 i32 i32 i32) (result i32) i32.const -1))"#);
    assert!(message.contains("interface version 2, and this crabsim offers version 1"), "{message}");
}

#[test]
fn a_module_importing_anything_but_crabsim_is_refused() {
    let message = refused(&format!(r#"(module {DECLARES_F} (import "wasi_snapshot_preview1" "clock_time_get" (func (param i32 i64 i32) (result i32))) (memory (export "memory") 1) (func (export "crabsim:f") (param i32 i32 i32 i32) (result i32) i32.const -1))"#));
    assert!(message.contains("imports `wasi_snapshot_preview1::clock_time_get`, which crabsim doesn't offer"), "{message}");
}

#[test]
fn a_module_without_crabsims_functions_is_refused() {
    let message = refused(r#"(module (memory (export "memory") 1))"#);
    assert!(message.contains("isn't a crabsim code module"), "{message}");
    let message = refused(&format!(r#"(module {DECLARES_F} (memory (export "memory") 1))"#));
    assert!(message.contains("exports no `crabsim:f`"), "{message}");
}

#[test]
fn a_module_keeping_state_in_hidden_globals_is_refused() {
    let message = refused(&format!(
        r#"(module {DECLARES_F} (global (mut i32) (i32.const 0)) (global (mut i32) (i32.const 0)) (memory (export "memory") 1) (func (export "crabsim:f") (param i32 i32 i32 i32) (result i32) i32.const -1))"#
    ));
    assert!(message.contains("globals it doesn't export"), "{message}");
}

#[test]
fn parameters_are_checked_against_the_function() {
    let library = library_with("routing", common::routing());
    let model = fork_model().model;
    let problems = library.bind("routing.every_nth", json!({"n": "three", "left": "Lfet", "colour": 1}).as_object().unwrap(), &names(&model)).unwrap_err();
    let messages: Vec<&str> = problems.iter().map(|problem| problem.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "`routing.every_nth` has no parameter `colour`; its parameters are every_nth(n: Int, left: Object, right: Object)",
            "parameter `n` of `routing.every_nth`: \"three\" isn't a whole number",
            "parameter `left` of `routing.every_nth`: there is no instance `Lfet`",
            "`routing.every_nth` needs its parameter `right`, of type Object",
        ]
    );
    assert!(library.bind("routing.every_second", &serde_json::Map::new(), &names(&model)).unwrap_err()[0].message.contains("has no function `every_second`; it has cycle, every_nth, own_time, pass, random_exit, report, shortest_queue, watch, with_setup"));
    assert!(library.bind("routes.every_nth", &serde_json::Map::new(), &names(&model)).unwrap_err()[0].message.contains("there is no code module `routes`"));
}


/// A clock standing still: the tests below only race, which reads no clock.
struct Still;

impl crabsim::Clock for Still {
    fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

/// A live session's log window: code's lines arrive as computed, racing too while asked for,
/// and going back drops those after the time gone to, which computing again sends anew.
#[test]
fn a_live_session_sends_code_log_lines_and_going_back_drops_the_later_ones() {
    let session = {
        let mut fork = fork_model();
        give_code(&mut fork.model, library_with("routing", common::routing()), &[("routing.report", json!({"drain": "Drain", "every": "1:00:00"}))], Options::default());
        fork.model.set_lifecycle_hook(Lifecycle::AfterInit, Some(0));
        crabsim::LiveSession::new(move || fork.model.build(0), Still)
    };
    let mut log = crabsim::code_log::CodeLog::default();
    let look = |log: &mut crabsim::code_log::CodeLog| {
        session.sync().unwrap();
        session.outputs().try_iter().for_each(|output| log.observe(&output));
        log.lines().map(|line| line.time).collect::<Vec<_>>()
    };
    session.set_animation(false).unwrap();
    session.go_to(secs(3 * 3600)).unwrap();
    let times = look(&mut log);
    assert_eq!(log.shown_count(), 1, "racing keeps no lines unless asked, Init's aside: {times:?}");

    session.reset().unwrap();
    assert!(look(&mut log).is_empty(), "Reset drops them all");
    session.set_log_while_racing(true).unwrap();
    session.go_to(secs(3 * 3600)).unwrap();
    let times = look(&mut log);
    assert_eq!(&times[..4], [secs(0), secs(3600), secs(7200), secs(10800)]);
    assert_eq!(log.shown_count(), 4);
    let first = log.lines().next().unwrap();
    assert_eq!((first.function.as_str(), first.object, first.message.as_str()), ("routing.report", None, "Drain has taken 0 MUs"));

    session.go_to(secs(5400)).unwrap();
    let times = look(&mut log);
    assert_eq!(log.shown_count(), 2, "going back drops the lines after it");
    // Halted, the session may compute ahead again, sending the later lines anew, once each.
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "no line twice: {times:?}");
    assert_eq!(&times[..2], [secs(0), secs(3600)]);
    session.go_to(secs(3 * 3600)).unwrap();
    let times = look(&mut log);
    assert_eq!(&times[..4], [secs(0), secs(3600), secs(7200), secs(10800)], "computed again, they come again");
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "no line twice: {times:?}");
}

/// A clock the test moves, for sessions animated.
#[derive(Clone, Default)]
struct Moved(Arc<Mutex<std::time::Duration>>);

impl crabsim::Clock for Moved {
    fn elapsed(&self) -> std::time::Duration {
        *self.0.lock().unwrap()
    }
}

/// A live session on the fork, `faults.count` logging a line at each MU entering Left, every 20 s.
fn counting_session() -> (crabsim::LiveSession, Moved, u32) {
    let mut fork = fork_model();
    give_code(&mut fork.model, library_with("faults", common::faults()), &[("faults.count", json!({}))], Options::default());
    fork.model.set_object_hooks(fork.left, ObjectHooks { on_entry: Some(crabsim::Hook::new(0)), ..ObjectHooks::default() });
    let clock = Moved::default();
    let (left, session_clock) = (fork.left, clock.clone());
    (crabsim::LiveSession::new(move || fork.model.build(0), session_clock), clock, left)
}

/// The log at `at` seconds, the session having got there with everything it reported taken in.
fn log_at(session: &crabsim::LiveSession, clock: &Moved, log: &mut crabsim::code_log::CodeLog, at: u64) {
    session.sync().unwrap();
    *clock.0.lock().unwrap() = std::time::Duration::from_secs(at);
    session.sync().unwrap();
    session.outputs().try_iter().for_each(|output| log.observe(&output));
}

/// The lines up to shown time, as a call's number and its time.
fn shown_lines(log: &crabsim::code_log::CodeLog) -> Vec<(String, SimTime)> {
    log.lines().take(log.shown_count()).map(|line| (line.message.clone(), line.time)).collect()
}

/// The window asks for the full state several times a second while an object window is open: the
/// lines computed ahead by then stay, so the log has them once shown time gets there.
#[test]
fn asking_a_live_session_for_its_state_keeps_the_log_lines_computed_ahead() {
    let (session, clock, left) = counting_session();
    let (plain, plain_clock, _) = counting_session();
    let (mut log, mut expected) = (crabsim::code_log::CodeLog::default(), crabsim::code_log::CodeLog::default());
    // Halting at Left's 5th line, so nothing is computed after it that would hide a loss.
    session.set_breakpoints(vec![crabsim::Breakpoint { object: Some(left), nth: Some(5), ..Default::default() }]).unwrap();
    session.start().unwrap();
    plain.start().unwrap();
    for at in (0..=300).step_by(10) {
        session.request_state().unwrap();
        log_at(&session, &clock, &mut log, at);
    }
    log_at(&plain, &plain_clock, &mut expected, log.shown().as_secs());
    let lines = shown_lines(&log);
    assert_eq!(lines.len(), 5, "halted at the breakpoint with every line up to it: {lines:?}");
    assert_eq!(lines, shown_lines(&expected));
}

/// An intervention and breakpoints changed throw away what was computed ahead, and computing it
/// again sends its lines anew: none twice, and none of the run that didn't come to be.
#[test]
fn what_an_intervention_throws_away_leaves_the_log_with_its_lines() {
    let (session, clock, left) = counting_session();
    let mut log = crabsim::code_log::CodeLog::default();
    session.start().unwrap();
    log_at(&session, &clock, &mut log, 100);
    let before = shown_lines(&log);
    assert!(log.lines().len() > before.len(), "lines are computed ahead");

    session.set_breakpoints(Vec::new()).unwrap();
    log_at(&session, &clock, &mut log, 101);
    let times: Vec<SimTime> = log.lines().map(|line| line.time).collect();
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "no line twice after breakpoints changed");

    session.pause(left).unwrap();
    log_at(&session, &clock, &mut log, 1_000);
    let lines = shown_lines(&log);
    assert!(lines.len() <= before.len() + 1, "Left is paused and takes no more MUs: {lines:?}");
    assert_eq!(lines[..before.len()], before);
}

/// A live session reports how fast it computes while asked, with each hook function's calls.
#[test]
fn a_live_session_reports_its_performance_with_codes_calls() {
    let session = {
        let fork = every_third(library_with("routing", common::routing()));
        crabsim::LiveSession::new(move || fork.model.build(0), Still)
    };
    session.set_performance(true).unwrap();
    session.set_animation(false).unwrap();
    session.go_to(secs(3 * 3600)).unwrap();
    session.sync().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    session.set_performance(true).unwrap();
    session.sync().unwrap();
    let reports: Vec<crabsim::SessionPerformance> = session.outputs().try_iter().filter_map(|output| match output {
        crabsim::SessionOutput::Performance(report) => Some(report),
        _ => None,
    }).collect();
    let last = reports.last().expect("a report once asked");
    assert!(last.events > 0);
    assert_eq!(last.shown, secs(3 * 3600));
    assert!(last.computed_to >= last.shown, "it computes ahead of shown time");
    assert_eq!(last.code.len(), 1);
    assert_eq!(last.code[0].function, "routing.every_nth");
    assert!(last.code[0].calls > 0 && last.code[0].fuel > 0);
}

fn hits(session: &crabsim::LiveSession) -> (Vec<crabsim::BreakHit>, Option<crabsim::RunState>) {
    session.sync().unwrap();
    let mut hits = Vec::new();
    let mut state = None;
    for output in session.outputs().try_iter() {
        match output {
            crabsim::SessionOutput::Breakpoint(hit) => hits.push(hit),
            crabsim::SessionOutput::State(now) => state = Some(now),
            _ => {}
        }
    }
    (hits, state)
}

/// A breakpoint on a hook halts a session at its call, with the full state there; the next hook
/// halts at the next call of any; without breakpoints it goes on as ever.
#[test]
fn a_breakpoint_halts_the_session_at_a_hook_and_the_next_hook_after_it() {
    let fork = every_third(library_with("routing", common::routing()));
    let at_fork = fork.fork;
    let session = crabsim::LiveSession::new(move || fork.model.build(0), Still);
    session.set_animation(false).unwrap();
    session.set_breakpoints(vec![crabsim::Breakpoint { object: Some(at_fork), ..Default::default() }]).unwrap();
    session.go_to(secs(3600)).unwrap();
    let (first, state) = hits(&session);
    assert_eq!(first.len(), 1, "halted at the first call");
    let state = state.expect("the full state there");
    assert_eq!(state.time, first[0].time);
    assert!(first[0].time < secs(3600));
    assert!(matches!(first[0].call.kind, crabsim::CallKind::Distribution { object, .. } if object == at_fork));

    session.next_hook().unwrap();
    let (second, _) = hits(&session);
    assert_eq!(second.len(), 1, "halted at the next call");
    assert!(second[0].time >= first[0].time);
    assert_ne!(second[0].call, first[0].call);

    session.set_breakpoints(Vec::new()).unwrap();
    session.go_to(secs(3600)).unwrap();
    let (none, state) = hits(&session);
    assert!(none.is_empty());
    assert_eq!(state.expect("a state at the end of the race").time, secs(3600));
}

#[test]
fn a_run_stops_before_the_nth_call_and_a_copy_shows_what_it_does() {
    let fork = every_third(library_with("routing", common::routing()));
    let mut whole = fork.model.build(0);
    whole.set_recording(Recording::ALL);
    let mut expected = whole.init().unwrap();
    expected.extend(whole.advance_to(secs(3600)).unwrap());

    let mut run = fork.model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    run.set_break_before(true);
    run.set_breakpoints(vec![crabsim::Breakpoint { object: Some(fork.fork), hook: Some(crabsim::HookPoint::Distribution), nth: Some(3), ..Default::default() }]);
    let failure = run.advance_to(secs(3600)).unwrap_err();
    occurrences.extend(failure.occurrences);
    let RunError::Breakpoint(hit) = failure.error else { panic!("{:?}", failure.error) };
    assert_eq!(hit.function.as_deref(), Some("routing.every_nth"));
    let pending = run.pending_call().cloned().expect("stopped before a call");
    assert_eq!(pending, hit.call);
    // Two MUs have left the fork; the third waits for its answer.
    assert_eq!(moves_to(&occurrences, fork.fork).len(), 2);

    // A copy makes the call alone: the third MU goes left.
    let mut copy = run.clone();
    let report = copy.make_pending_call(None).unwrap().expect("a call");
    assert_eq!(report.decision, Some(crabsim::Decision::Successor(fork.left)));
    assert!(copy.pending_call().is_none());

    // Going on makes it and gives exactly what a run without stopping gives.
    occurrences.extend(run.advance_to(secs(3600)).unwrap());
    assert_eq!(occurrences, expected);
}

#[test]
fn a_copy_of_a_stopped_run_calls_another_function_instead() {
    let fork = every_third(library_with("routing", common::routing()));
    let mut run = fork.model.build(0);
    run.init().unwrap();
    run.set_break_before(true);
    run.set_breakpoints(vec![crabsim::Breakpoint { object: Some(fork.fork), ..Default::default() }]);
    assert!(matches!(run.advance_to(secs(3600)).unwrap_err().error, RunError::Breakpoint(_)));
    let mut copy = run.clone();
    let code = copy.hooks_mut().and_then(|hooks| hooks.as_any_mut()).and_then(|any| any.downcast_mut::<Code>()).expect("the run's code");
    let model = &fork.model;
    let binding = code.library().bind("routing.every_nth", json!({"n": 1, "left": "Left", "right": "Right"}).as_object().unwrap(), &names(model)).unwrap();
    let other = code.bind_more(binding).unwrap();
    code.time_every_call();
    let report = copy.make_pending_call(Some(other)).unwrap().unwrap();
    assert_eq!(report.decision, Some(crabsim::Decision::Successor(fork.left)), "every first MU goes left");
    let code = copy.hooks().and_then(|hooks| hooks.as_any()).and_then(|any| any.downcast_ref::<Code>()).unwrap();
    assert!(code.last_call().unwrap().fuel > 0);
}
