//! Debugging user code (spec issue 156, PR 3c-1), through `call(name, JSON)` as an agent calls
//! it: a paused run stopping just before a hook, what the call does made on a copy, another
//! function tried at the stop, stepping, going on and ending.

mod common;

use common::Setup;
use serde_json::{json, Value};

fn repository() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The routing example's model, its fork sending every third MU left, with its module in `code/`.
fn with_routing(setup: Setup) -> Setup {
    setup.folder.write("every-nth.json", &std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap());
    std::fs::create_dir_all(setup.folder.join("code")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/routing.wasm")).unwrap();
    setup
}

fn named<'a>(objects: &'a Value, name: &str) -> &'a Value {
    objects.as_array().unwrap().iter().find(|object| object["name"] == name).unwrap_or_else(|| panic!("{name} not in {objects}"))
}

#[test]
fn a_run_stops_before_the_nth_call_and_shows_what_it_will_do() {
    let setup = with_routing(Setup::new("debug-nth"));
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "object": "Fork", "hook": "distribution", "call": 3 }] }));
    let call = &stop["call"];
    assert_eq!(call["function"], "routing.every_nth");
    assert_eq!(call["hook"], "distribution");
    assert_eq!(call["object"], "Fork");
    assert!(call["mu"]["id"].is_u64());
    // Every third MU goes left, as the call made on a copy says.
    let outcome = &stop["outcome"];
    assert_eq!(outcome["answer"], "to Left", "{stop}");
    assert!(outcome["fuel"].as_u64().unwrap() > 0);
    // The call's object and its neighbours.
    let objects = &stop["objects"];
    assert_eq!(named(objects, "Fork")["role"], "call");
    assert_eq!(named(objects, "Left")["role"], "successor");
    assert_eq!(named(objects, "Right")["role"], "successor");
    assert_eq!(named(objects, "Source")["role"], "predecessor");
    assert!(named(objects, "Fork")["mus"].as_array().unwrap().contains(&call["mu"]["id"]), "the MU waits at the fork: {objects}");

    // Another value, on a copy: every MU left; the run itself is unchanged.
    let tried = setup.ok("debug_try", json!({ "with": { "n": 1, "left": "Right", "right": "Left" } }));
    assert_eq!(tried["answer"], "to Right", "{tried}");
    let again = setup.ok("debug_try", json!({ "function": "routing.shortest_queue" }));
    assert_eq!(again["function"], "routing.shortest_queue");
    assert!(again["answer"].as_str().unwrap().starts_with("to "), "{again}");
    assert_eq!(setup.err("debug_try", json!({ "function": "routing.nothing" }))["kind"], "invalid_input");

    // The next call, whatever it is, comes after this one.
    let next = setup.ok("debug_step", json!({}));
    assert!(next["call"].is_object(), "{next}");
    assert_ne!(next["call"]["mu"]["id"], call["mu"]["id"]);

    // With no breakpoints it runs to its end.
    let end = setup.ok("debug_continue", json!({ "breakpoints": [] }));
    assert!(end["ended"].as_str().unwrap().contains("end"), "{end}");
    assert!(end.get("call").is_none());

    assert_eq!(setup.ok("debug_stop", json!({}))["stopped"], true);
    assert_eq!(setup.err("debug_continue", json!({}))["kind"], "not_found");
    assert_eq!(setup.ok("debug_stop", json!({}))["stopped"], false);
}

#[test]
fn a_timer_shows_its_log_and_actions() {
    let setup = with_routing(Setup::new("debug-timer"));
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "hook": "timer" }] }));
    assert_eq!(stop["time"], "01:00:00", "the report's first timer: {stop}");
    assert_eq!(stop["call"]["function"], "routing.report");
    let outcome = &stop["outcome"];
    assert!(outcome["log"][0].as_str().unwrap().starts_with("Drain has taken"), "{outcome}");
    assert_eq!(outcome["actions"], json!(["call again after 01:00:00 with 0"]));
    // The first after a time.
    let later = setup.ok("debug_continue", json!({ "breakpoints": [{ "function": "routing.report", "after": "3h" }] }));
    assert_eq!(later["time"], "03:00:00", "{later}");
    let none = setup.ok("debug_continue", json!({}));
    assert!(none["ended"].is_string(), "only the first after 3h: {none}");
}

#[test]
fn an_observer_stops_saying_what_changed() {
    let setup = with_routing(Setup::new("debug-observer"));
    let mut model: Value = serde_json::from_str(&std::fs::read_to_string(setup.folder.join("every-nth.json")).unwrap()).unwrap();
    let left = model["instances"].as_array_mut().unwrap().iter_mut().find(|instance| instance["name"] == "Left").unwrap();
    left["attributes"]["on_change"] = json!({ "idle": { "function": "routing.watch", "with": {} }, "busy": { "function": "routing.watch", "with": {} } });
    setup.folder.write("every-nth.json", &model.to_string());
    // The first MU into Left turns idle off, then busy on: the state it left, then the one it
    // entered, each with its old and new value.
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "hook": "on_change", "object": "Left" }] }));
    let call = &stop["call"];
    assert_eq!((call["function"].clone(), call["hook"].clone(), call["object"].clone()), (json!("routing.watch"), json!("on_change"), json!("Left")), "{stop}");
    assert_eq!(call["changed"], json!({ "attribute": "idle", "old": "true", "new": "false" }), "{stop}");
    assert_eq!(stop["outcome"]["log"][0], "Left Is(Idle) turned from true to false", "{stop}");
    let next = setup.ok("debug_continue", json!({}));
    assert_eq!(next["call"]["changed"], json!({ "attribute": "busy", "old": "false", "new": "true" }), "{next}");
    assert_eq!(next["time"], stop["time"]);
}

#[test]
fn a_breakpoint_on_one_row_stops_only_at_its_calls() {
    let setup = with_routing(Setup::new("debug-row"));
    let mut model: Value = serde_json::from_str(&std::fs::read_to_string(setup.folder.join("every-nth.json")).unwrap()).unwrap();
    for name in ["Left", "Right"] {
        let instance = model["instances"].as_array_mut().unwrap().iter_mut().find(|instance| instance["name"] == name).unwrap();
        instance["attributes"]["on_change"] = json!({ "idle": { "function": "routing.watch" }, "busy": { "function": "routing.watch" } });
    }
    setup.folder.write("every-nth.json", &model.to_string());
    // Only Left's row on busy: never idle, never Right.
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "object": "Left", "attribute": "busy" }] }));
    assert_eq!((stop["call"]["hook"].clone(), stop["call"]["object"].clone()), (json!("on_change"), json!("Left")), "{stop}");
    assert_eq!(stop["call"]["changed"], json!({ "attribute": "busy", "old": "false", "new": "true" }), "{stop}");
    let next = setup.ok("debug_continue", json!({}));
    assert_eq!((next["call"]["object"].clone(), next["call"]["changed"].clone()), (json!("Left"), json!({ "attribute": "busy", "old": "true", "new": "false" })), "{next}");
    setup.ok("debug_stop", json!({}));

    // A row nothing has, or a hook that isn't an observer's, is refused, naming what is observed.
    let refused = setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "object": "Left", "attribute": "failed" }] }));
    assert_eq!(refused["kind"], "invalid_input");
    assert!(refused["message"].as_str().unwrap().contains("rows observe busy, idle"), "{refused}");
    let refused = setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "hook": "on_entry", "attribute": "busy" }] }));
    assert!(refused["message"].as_str().unwrap().contains("its `hook` is on_change"), "{refused}");
}

#[test]
fn a_stored_run_is_reproduced_and_wrong_input_is_refused() {
    let setup = with_routing(Setup::new("debug-stored"));
    let run = setup.start(json!({ "model": "every-nth.json", "length": "2h", "seed": 4 }));
    setup.finished(&run);
    let stop = setup.ok("debug_start", json!({ "run": run, "breakpoints": [{ "object": "Fork" }] }));
    assert_eq!(stop["call"]["object"], "Fork");
    assert!(stop["notes"][0].as_str().unwrap().contains("as it is in `code/` now"));

    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "function": "routing.nothing" }] }))["kind"], "not_found");
    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "object": "Nobody" }] }))["kind"], "not_found");
    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "hook": "sometimes" }] }))["kind"], "invalid_input");
    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json", "run": run }))["kind"], "invalid_input");
    setup.folder.write("plain.json", &common::demo_text());
    assert_eq!(setup.err("debug_start", json!({ "path": "plain.json" }))["kind"], "invalid_input", "no code to stop at");
}

#[test]
fn a_models_own_code_is_debugged_only_by_its_claim_holder() {
    let setup = with_routing(Setup::agent("debug-own"));
    std::fs::create_dir_all(setup.folder.join("code/models/every-nth")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/models/every-nth/routing.wasm")).unwrap();
    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json" }))["kind"], "not_editor");
    setup.ok("claim_model", json!({ "path": "every-nth.json", "goal": "find why MUs go left", "doing": "debugging" }));
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json" }));
    assert!(stop["call"].is_object());
}

/// The routing example as a shared module built with debug information, its sources beside it.
fn with_routing_debug(setup: Setup) -> Setup {
    setup.folder.write("every-nth.json", &std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap());
    std::fs::create_dir_all(setup.folder.join("code/routing/src")).unwrap();
    std::fs::copy(crabsim_code::testing::routing_debug(), setup.folder.join("code/routing.wasm")).unwrap();
    std::fs::copy(repository().join("code-examples/routing/src/lib.rs"), setup.folder.join("code/routing/src/lib.rs")).unwrap();
    setup
}

/// The line of `every_nth` choosing the successor.
fn answer_line() -> u64 {
    let source = std::fs::read_to_string(repository().join("code-examples/routing/src/lib.rs")).unwrap();
    source.lines().position(|line| line.contains("Answer::Successor(if count % n == 0")).unwrap() as u64 + 1
}

#[test]
fn a_line_breakpoint_stops_inside_the_call_with_its_source_stack_and_variables() {
    let setup = with_routing_debug(Setup::new("debug-line"));
    let line = answer_line();
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": line }] }));
    assert_eq!(stop["call"]["function"], "routing.every_nth", "{stop}");
    assert!(stop.get("outcome").is_none(), "the call is under way: {stop}");
    let at = &stop["line"];
    assert_eq!(at["module"], "routing");
    assert_eq!(at["at"], format!("src/lib.rs:{line}"));
    assert!(at["source"].as_array().unwrap().iter().any(|text| text.as_str().unwrap().starts_with(&format!(">{line:>4}  "))), "{at}");
    assert!(at["stack"][0].as_str().unwrap().contains("every_nth"), "{at}");
    let variables = at["variables"].as_array().unwrap();
    for shown in ["n: i64 = 3", "left: Object = Left", "right: Object = Right", "count: i64 = 1"] {
        assert!(variables.contains(&json!(shown)), "{shown} in {variables:?}");
    }
    assert_eq!(named(&stop["objects"], "Fork")["role"], "call");
    assert_eq!(setup.err("debug_try", json!({}))["kind"], "invalid_input", "no copy to try on inside a call");

    // The next stop at the line is the next call's, with its own count.
    let next = setup.ok("debug_continue", json!({}));
    assert!(next["line"]["variables"].as_array().unwrap().contains(&json!("count: i64 = 2")), "{next}");

    // Stepping on leaves the call, and stops before the next one.
    let mut stop = setup.ok("debug_step", json!({}));
    for _ in 0..5 {
        if stop.get("line").is_none() {
            break;
        }
        stop = setup.ok("debug_step", json!({}));
    }
    assert!(stop.get("line").is_none() && stop["outcome"].is_object(), "{stop}");
    // And from there, into that call's first line.
    let into = setup.ok("debug_step", json!({}));
    assert!(into["line"]["at"].as_str().unwrap().starts_with("src/lib.rs:"), "{into}");

    // Breakpoints changed at a line, then debug_stop ends the run inside the call.
    let end = setup.ok("debug_continue", json!({ "breakpoints": [] }));
    assert!(end["ended"].as_str().unwrap().contains("end"), "{end}");
    let again = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": line, "module": "routing", "file": "lib.rs" }] }));
    assert!(again["line"].is_object());
    assert_eq!(setup.ok("debug_stop", json!({}))["stopped"], true);
    assert_eq!(setup.err("debug_continue", json!({}))["kind"], "not_found");
}

#[test]
fn a_line_breakpoint_needs_code_with_debug_information() {
    let setup = with_routing(Setup::new("debug-no-lines"));
    let refused = setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": 12 }] }));
    assert_eq!(refused["kind"], "invalid_input");
    assert!(refused["message"].as_str().unwrap().contains("no debug information"), "{refused}");
    let setup = with_routing_debug(Setup::new("debug-bad-lines"));
    assert!(setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": 12, "file": "src/main.rs" }] }))["message"].as_str().unwrap().contains("no source file `src/main.rs`"));
    assert_eq!(setup.err("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": 12, "object": "Fork" }] }))["kind"], "invalid_input");
    // A line without code moves to the next one with some, and says so.
    let moved = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "line": answer_line() - 7 }] }));
    assert!(moved["notes"].as_array().unwrap().iter().any(|note| note.as_str().unwrap().contains("has no code, so the breakpoint stops at line")), "{moved}");
}

/// The routing example's model, Left's process time by code: 20 s, and 30 s of setup before an MU
/// of another class than the last.
fn with_process_time(name: &str) -> Setup {
    let setup = with_routing(Setup::new(name));
    let mut model: Value = serde_json::from_str(&setup.folder.read("every-nth.json")).unwrap();
    model["instances"][2]["attributes"]["process_time"] = json!({ "code": { "function": "routing.with_setup", "with": { "setup": "30s" } }, "default": "0:20" });
    setup.folder.write("every-nth.json", &model.to_string());
    setup
}

#[test]
fn a_breakpoint_stops_before_a_process_time_by_code_and_shows_the_time_it_gives() {
    let setup = with_process_time("debug-process-time");
    let stop = setup.ok("debug_start", json!({ "path": "every-nth.json", "breakpoints": [{ "hook": "process_time" }] }));
    let call = &stop["call"];
    assert_eq!((&call["function"], &call["hook"], &call["object"]), (&json!("routing.with_setup"), &json!("process_time"), &json!("Left")), "{stop}");
    assert!(call["mu"]["id"].is_u64(), "{stop}");
    assert!(stop["outcome"]["answer"].as_str().unwrap().contains("00:00:20"), "{stop}");
    // Another function that gives a time, and one that doesn't, which no process time can name.
    let tried = setup.ok("debug_try", json!({ "function": "routing.own_time" }));
    assert!(tried["answer"].as_str().unwrap().contains("00:00:20"), "{tried}");
    let refused = setup.err("debug_try", json!({ "function": "routing.shortest_queue" }));
    assert_eq!(refused["kind"], "invalid_input", "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("a process time needs a Time"), "{refused}");
    // The same check at a distribution.
    setup.ok("debug_continue", json!({ "breakpoints": [{ "hook": "distribution" }] }));
    let refused = setup.err("debug_try", json!({ "function": "routing.own_time" }));
    assert!(refused["message"].as_str().unwrap().contains("a distribution needs an Answer"), "{refused}");
    // A hook that isn't one names those there are.
    let refused = setup.err("debug_continue", json!({ "breakpoints": [{ "hook": "on_time" }] }));
    assert!(refused["message"].as_str().unwrap().contains("process_time"), "{refused}");
}

#[test]
fn a_model_with_a_process_time_by_code_is_summed_up_and_its_decisions_say_so() {
    let setup = with_process_time("debug-summed-up");
    let described = setup.ok("describe_model", json!({ "path": "every-nth.json" }));
    assert_eq!(described["code"]["process_times"], json!({ "count": 1, "names": ["Left"] }), "{described}");
    let run = setup.ok("start_run", json!({ "model": "every-nth.json", "length": "10min", "observations": 1 }));
    setup.catalogue.wait_for_runs();
    let decisions = setup.ok("get_decisions", json!({ "run": run["run"], "object": "Left" }));
    let decisions = decisions["decisions"].as_array().unwrap();
    assert!(decisions.iter().any(|decision| decision["by"] == "process_time_code"), "{decisions:?}");
}
