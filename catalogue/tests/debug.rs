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
