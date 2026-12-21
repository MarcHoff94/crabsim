//! Hooks in model files (ADR 0029, spec issue 156, PR 2): read, written, checked against their
//! code and run.

use crabsim::{Recording, SimTime, TriggerPoint};
use crabsim_model::crabsim_code::{testing, Library, Options};
use crabsim_model::{load, DistributionStrategy};
use serde_json::{json, Value};
use std::path::PathBuf;

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

/// The example model in `code-examples/routing`.
fn every_nth() -> Value {
    serde_json::from_str(&std::fs::read_to_string(testing::repository().join("code-examples/routing/every-nth.json")).unwrap()).unwrap()
}

/// A models folder of its own holding the example module in `code/`.
fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("code-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("code")).unwrap();
    std::fs::copy(testing::routing(), folder.join("code/routing.wasm")).unwrap();
    folder
}

fn messages(problems: &[crabsim_model::Problem]) -> Vec<String> {
    problems.iter().map(ToString::to_string).collect()
}

#[test]
fn hooks_are_read_and_written_back_the_same() {
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "0:30" } }, "at": ["rear", "front"] });
    file["instances"][3]["attributes"]["on_exit"] = json!({ "code": { "function": "routing.shortest_queue" } });
    let model = load(&file.to_string()).unwrap();
    let fork = &model.instances[1].attributes;
    let Some(DistributionStrategy::Code(code)) = &fork.distribution else { panic!("a code distribution") };
    assert_eq!(code.code.function, "routing.every_nth");
    assert_eq!(code.default, DistributionStrategy::RoundRobin);
    assert_eq!(model.instances[2].attributes.on_entry.as_ref().unwrap().at, [TriggerPoint::Front, TriggerPoint::Rear], "front first");
    assert!(model.hooks.after_init.is_some());
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["instances"][2]["attributes"]["on_entry"]["at"], json!(["front", "rear"]));
    assert_eq!(saved["instances"][3]["attributes"]["on_exit"], json!({ "code": { "function": "routing.shortest_queue" } }), "the booking point alone and no parameters are left out");
    assert_eq!(saved["hooks"]["after_init"]["code"]["function"], "routing.report");
}

#[test]
fn a_hooks_shape_is_checked_without_its_code() {
    let mut file = every_nth();
    file["instances"][1]["attributes"]["distribution"] = json!({ "code": { "function": "every_nth", "with": 3 }, "asked_on_entry": "middle" });
    file["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.report" }, "at": ["back"] });
    file["instances"][4]["attributes"]["on_exit"] = json!({ "code": { "function": "routing.report" } });
    file["hooks"]["after_reset"] = json!({ "function": "routing.report" });
    let problems = messages(&load(&file.to_string()).unwrap_err());
    for expected in [
        "/instances/1/attributes/distribution/code/function \"Fork\": \"every_nth\" isn't a function's name: write \"<module>.<function>\", such as \"routing.every_nth\"",
        "/instances/1/attributes/distribution/code/with \"Fork\": `with` holds the function's parameters by name, such as {\"n\": 3}",
        "/instances/1/attributes/distribution/asked_on_entry \"Fork\": `asked_on_entry` is a trigger point: \"front\", \"booking_point\" or \"rear\"",
        "/instances/2/attributes/on_entry/at \"Left\": a trigger point is \"front\", \"booking_point\" or \"rear\"",
        "/hooks/after_reset/function: unknown field `function` in a hook",
    ] {
        assert!(problems.iter().any(|problem| problem == expected), "missing {expected:?} in {problems:#?}");
    }
    assert!(problems.iter().any(|problem| problem.starts_with("/instances/4/attributes/on_exit \"Drain\"")), "a Drain has no hook on exit: {problems:#?}");
}

#[test]
fn a_cross_conveyors_distribution_moment_cant_move() {
    let file = json!({
        "format_version": 3,
        "instances": [
            { "name": "Cross", "class": "CrossConveyor", "attributes": { "distribution": { "code": { "function": "routing.shortest_queue" }, "asked_on_entry": "front" } } }
        ]
    });
    let problems = messages(&load(&file.to_string()).unwrap_err());
    assert_eq!(problems, ["/instances/0/attributes/distribution/asked_on_entry \"Cross\": a cross conveyor's distribution always runs as it lets the MU in, so its moment can't move"]);
}

#[test]
fn hooks_are_checked_against_their_code_where_they_are_written() {
    let mut file = every_nth();
    file["classes"] = json!([{ "name": "Fast", "parent": "Station", "attributes": { "on_entry": { "code": { "function": "routing.every_second" } } } }]);
    file["instances"][2]["class"] = json!("Fast");
    file["instances"][1]["attributes"]["distribution"]["code"]["with"] = json!({ "n": 1.5, "left": "Lfet", "right": "Right" });
    file["instances"][3]["attributes"]["on_exit"] = json!({ "code": { "function": "sorting.by_class" } });
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.code_modules(), ["routing", "sorting"]);
    let (library, problems) = model.load_code(&folder("checked"), None);
    assert_eq!(messages(&problems), ["/instances/3/attributes/on_exit/code/function \"Right\": there is no code module `sorting`: no file code/sorting.wasm"]);
    assert_eq!(
        messages(&model.code_problems(&library)),
        [
            "/classes/0/attributes/on_entry/code/function \"Fast\": code module `routing` has no function `every_second`; it has cycle, every_nth, pass, random_exit, report, shortest_queue, watch",
            "/instances/1/attributes/distribution/code/with/n \"Fork\": parameter `n` of `routing.every_nth`: 1.5 isn't a whole number",
            "/instances/1/attributes/distribution/code/with/left \"Fork\": parameter `left` of `routing.every_nth`: there is no instance `Lfet`",
            "/instances/3/attributes/on_exit/code/function \"Right\": there is no code module `sorting`",
        ]
    );
}

#[test]
fn a_model_file_runs_with_its_code() {
    let folder = folder("runs");
    let model = load(&every_nth().to_string()).unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = lines.clone();
    let options = Options { log: Some(std::sync::Arc::new(move |line: &crabsim_model::crabsim_code::LogLine| sink.lock().unwrap().push(line.to_string()))), ..Options::default() };
    let description = model.to_description_in(&folder, None, options).unwrap();
    let mut run = description.build(0);
    run.set_recording(Recording::NOTHING);
    run.init().unwrap();
    run.advance_to(secs(2 * 3600)).unwrap();
    let state = run.state();
    let (left, right) = (state.objects[2].statistics.mus_in, state.objects[3].statistics.mus_in);
    assert!(left > 200 && right == 2 * left || right == 2 * left + 1 || right == 2 * left + 2, "every third MU left: {left} left, {right} right");
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 3, "at Init and every hour: {lines:?}");
    assert!(lines[1].starts_with("01:00:00  -  routing.report: Drain has taken "), "{lines:?}");
}

#[test]
fn a_model_without_code_builds_as_ever() {
    let model = load(&std::fs::read_to_string(testing::repository().join("models/demo.json")).unwrap()).unwrap();
    assert!(!model.has_code());
    let with = model.to_description_with_code(std::sync::Arc::new(Library::new()), Options::default()).unwrap();
    let without = model.to_description();
    let run = |description: crabsim::ModelDescription| {
        let mut run = description.build(3);
        run.set_recording(Recording::ALL);
        let mut occurrences = run.init().unwrap();
        occurrences.extend(run.advance_to(secs(3600)).unwrap());
        (occurrences, run.state())
    };
    assert_eq!(run(with), run(without));
}

#[test]
fn libraries_and_publish_entries_are_read_and_written_back_the_same() {
    let mut file = every_nth();
    file["libraries"] = json!({ "sorting": 2, "routing_v": 1 });
    file["requests"] = json!([{ "id": "r1", "reason": "share it", "agent": "claude-code", "publish": { "module": "routing", "library": "sorting", "version": 3 } }]);
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.library_version("sorting"), Some(2));
    assert_eq!(model.requests[0].publish, Some(crabsim_model::Publish { module: "routing".into(), library: "sorting".into(), version: 3 }));
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert!(saved.contains("\"libraries\""), "{saved}");

    file["libraries"] = json!({ "Sorting": 1, "fine": 0 });
    file["requests"][0]["publish"]["version"] = json!(0);
    let problems = messages(&load(&file.to_string()).unwrap_err());
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("`Sorting` isn't a library's name")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("library `fine` needs the version")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("a publish entry has")), "{problems:?}");
}

#[test]
fn a_hook_calls_a_library_the_model_names_at_its_version() {
    let folder = folder("library");
    std::fs::remove_file(folder.join("code/routing.wasm")).unwrap();
    std::fs::create_dir_all(folder.join("code/lib/routing")).unwrap();
    std::fs::copy(testing::routing(), folder.join("code/lib/routing/v2.wasm")).unwrap();
    let mut file = every_nth();
    file["libraries"] = json!({ "routing": 2 });
    let model = load(&file.to_string()).unwrap();
    let (library, problems) = model.load_code(&folder, Some("line.json"));
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.code_problems(&library).is_empty());

    // Another version isn't there; nor may the model's own code have a module of its name.
    file["libraries"] = json!({ "routing": 1 });
    let (_, problems) = load(&file.to_string()).unwrap().load_code(&folder, Some("line.json"));
    assert_eq!(problems[0].pointer, "/libraries/routing");
    assert!(problems[0].message.contains("no library `routing` version 1"), "{problems:?}");
    file["libraries"] = json!({ "routing": 2 });
    std::fs::create_dir_all(folder.join("code/models/line/routing")).unwrap();
    let (_, problems) = load(&file.to_string()).unwrap().load_code(&folder, Some("line.json"));
    assert!(problems[0].message.contains("ambiguous"), "{problems:?}");
}

// Observers (ADR 0038).

#[test]
fn an_observer_is_read_and_written_back_canonical() {
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "routing.pass" }, "when": ["state  in failed,blocked", "mus>=3", "process_time > 90s", "state"] });
    file["instances"][3]["attributes"]["on_change"] = json!({ "code": { "function": "routing.pass" } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.check().is_empty(), "{:?}", model.check());
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["instances"][2]["attributes"]["on_change"]["when"], json!(["state in failed, blocked", "mus >= 3", "process_time > 90s", "state"]));
    assert_eq!(saved["instances"][3]["attributes"]["on_change"], json!({ "code": { "function": "routing.pass" } }), "without `when`, every value");
}

#[test]
fn an_observers_entries_are_checked_against_what_it_observes() {
    let mut file = every_nth();
    file["classes"] = json!([
        { "name": "Part", "parent": "MU", "attributes": {
            "mu_attributes": { "quality": { "type": "text", "default": "good" }, "order": { "type": "int" } },
            "on_change": { "code": { "function": "routing.pass" }, "when": ["quality = scarp", "order >= 2", "colour", "order"] }
        } }
    ]);
    file["instances"][0]["attributes"]["mu_values"] = json!({ "quality": "scrap" });
    file["instances"][0]["attributes"]["mu_class"] = json!("Part");
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "routing.pass" }, "when": ["state = holding", "mus >= 2.5", "process_time > 90", "queue", "state in failed, blocked"] });
    file["instances"][4]["attributes"]["on_change"] = json!({ "code": { "function": "routing.pass" }, "when": ["process_time > 1s", "state ="] });
    let model = load(&file.to_string());
    let problems = match model {
        Ok(model) => model.check(),
        Err(problems) => problems,
    };
    let messages = messages(&problems);
    for expected in [
        "/instances/2/attributes/on_change/when/0 \"Left\": a Station is never holding",
        "/instances/2/attributes/on_change/when/1 \"Left\": `mus` is compared with a whole number of MUs, such as `mus >= 3`, not `2.5`",
        "/instances/2/attributes/on_change/when/2 \"Left\": `process_time` is compared with a time and its unit, such as `process_time > 90s` or `1:30`, not `90`",
        "/instances/4/attributes/on_change/when/0 \"Drain\": a Drain has no process time",
        "/instances/4/attributes/on_change/when/1 \"Drain\": `state =` names no state",
    ] {
        assert!(messages.iter().any(|message| message == expected), "{expected}\n{messages:#?}");
    }
    assert!(messages.iter().any(|message| message.starts_with("/instances/2/attributes/on_change/when/3 \"Left\": `queue` isn't a value of an object")), "{messages:#?}");
    assert!(messages.iter().any(|message| message.starts_with("/classes/0/attributes/on_change/when/0 \"Part\":") && message.contains("scarp")), "{messages:#?}");
    assert!(messages.iter().any(|message| message.starts_with("/classes/0/attributes/on_change/when/2 \"Part\": the MU class has no attribute `colour`")), "{messages:#?}");
    assert!(!messages.iter().any(|message| message.contains("when/4") || message.contains("when/1 \"Part\"") || message.contains("when/3 \"Part\"")), "the rest fit: {messages:#?}");
}

#[test]
fn one_entry_is_checked_as_a_form_types_it() {
    let mut file = every_nth();
    file["classes"] = json!([
        { "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "quality": { "type": "text", "default": "good" }, "order": { "type": "int" } } } }
    ]);
    file["instances"][0]["attributes"]["mu_values"] = json!({ "quality": "scrap" });
    file["instances"][0]["attributes"]["mu_class"] = json!("Part");
    let model = load(&file.to_string()).unwrap();
    let problem = |class: &str, entry: &str| model.observer_entry_problem(class, entry);
    for fits in ["state in failed, blocked", "mus >= 3", "process_time > 90s", "state"] {
        assert_eq!(problem("Station", fits), None, "{fits}");
    }
    assert_eq!(problem("Station", "state = holding").as_deref(), Some("a Station is never holding"));
    assert_eq!(problem("Drain", "process_time > 1s").as_deref(), Some("a Drain has no process time"));
    assert_eq!(problem("Station", "state =").as_deref(), Some("`state =` names no state"));
    assert_eq!(problem("Part", "quality = scrap"), None);
    assert_eq!(problem("Part", "order >= 2"), None);
    assert!(problem("Part", "quality = scarp").is_some_and(|problem| problem.contains("scarp")));
    assert!(problem("Part", "colour").is_some_and(|problem| problem.starts_with("the MU class has no attribute `colour`")));
    // A class that isn't there has nothing to fit: only the entry's form is checked.
    assert_eq!(problem("Nowhere", "mus >= 3"), None);
    assert!(problem("Nowhere", "mus >=").is_some());
}

#[test]
fn an_observer_runs_with_its_code() {
    let folder = folder("observer");
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00:00" } }, "when": ["state = busy"] });
    let model = load(&file.to_string()).unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = lines.clone();
    let options = Options { log: Some(std::sync::Arc::new(move |line: &crabsim_model::crabsim_code::LogLine| sink.lock().unwrap().push(line.to_string()))), ..Options::default() };
    let mut run = model.to_description_in(&folder, None, options).unwrap().build(0);
    run.init().unwrap();
    run.advance_to(secs(600)).unwrap();
    let lines = lines.lock().unwrap();
    let observed: Vec<&String> = lines.iter().filter(|line| line.contains("Left")).collect();
    assert!(observed.len() >= 2, "Left turns busy and back at least once in 10 minutes: {lines:?}");
}

#[test]
fn a_module_built_before_observers_cant_be_an_observers() {
    let folder = folder("old-module");
    // The module as one built before observers' rows declares its functions: `1.1|` rather than
    // `1.2|`.
    let bytes = std::fs::read(folder.join("code/routing.wasm")).unwrap();
    let old: Vec<u8> = String::from_utf8_lossy(&bytes).contains("1.2|").then(|| {
        let mut bytes = bytes.clone();
        let mut at = 0;
        while let Some(found) = bytes[at..].windows(4).position(|window| window == b"1.2|") {
            bytes[at + found..at + found + 4].copy_from_slice(b"1.1|");
            at += found + 4;
        }
        bytes
    }).expect("the module declares its functions with addition 2");
    std::fs::write(folder.join("code/routing.wasm"), old).unwrap();
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "routing.pass" } });
    let model = load(&file.to_string()).unwrap();
    let problems = model.to_description_in(&folder, None, Options::default()).err().expect("refused");
    assert_eq!(
        messages(&problems),
        ["/instances/2/attributes/on_change/code/function \"Left\": code module `routing` was built before crabsim's observers gave old and new values, so its functions can't be an observer's: build it again against this crabsim's crabsim-guest (build_code)"]
    );
    // Its other hooks run as ever.
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.pass" } });
    assert!(load(&file.to_string()).unwrap().to_description_in(&folder, None, Options::default()).is_ok());
}
