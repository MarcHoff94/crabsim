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

/// A project's folder of its own holding the example module in `code/`.
fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("code-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("code")).unwrap();
    std::fs::copy(testing::routing(), folder.join("code/routing.wasm")).unwrap();
    folder
}

/// Makes the folder's module one as it was built with the interface's `addition`, 1 or 2: it
/// declares its functions with that addition, `1.1|` rather than `1.6|`, and not what they give
/// back.
fn built_before(folder: &std::path::Path, addition: u8) {
    let wasm = folder.join("code/routing.wasm");
    let mut bytes = std::fs::read(&wasm).unwrap();
    let mut functions = 0;
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(4).position(|window| window == b"1.6|") {
        let start = at + found;
        let end = start + bytes[start..].iter().position(|byte| *byte == b'\n').expect("a declaration ends its line");
        bytes[start + 2] = b'0' + addition;
        let gives = start + bytes[start..end].windows(2).position(|window| window == b"->").expect("it says what it gives back");
        bytes[gives..end].fill(b' ');
        functions += 1;
        at = end;
    }
    assert!(functions > 0, "the module declares its functions with addition 5");
    std::fs::write(wasm, bytes).unwrap();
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
    let (library, problems) = model.load_code(folder("checked"), None);
    assert_eq!(messages(&problems), ["/instances/3/attributes/on_exit/code/function \"Right\": there is no code module `sorting`: no file code/sorting.wasm"]);
    assert_eq!(
        messages(&model.code_problems(&library)),
        [
            "/classes/0/attributes/on_entry/code/function \"Fast\": code module `routing` has no function `every_second`; it has cycle, every_nth, own_time, pass, random_exit, report, shortest_queue, watch, with_setup",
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
    file["requests"] = json!([
        { "id": "r1", "reason": "share it", "agent": "claude-code", "publish": { "module": "routing", "library": "sorting", "version": 3 } },
        { "id": "r2", "reason": "the newer belts", "agent": "claude-code", "use_library": { "library": "conveyors", "version": 4 } },
        { "id": "r3", "reason": "faster belts", "agent": "claude-code", "grant": { "library": "conveyors" } },
        { "id": "r4", "reason": "the faster belts are done", "agent": "claude-code", "publish": { "library": "conveyors", "version": 5 } },
        { "id": "r5", "reason": "robots, with both pallets", "agent": "claude-code", "use_library": { "library": "robots", "version": 2, "versions": { "conveyors": "keep", "pallets": 3 } } },
        { "id": "r6", "reason": "the belts are fast enough", "agent": "claude-code", "discard_library_draft": { "library": "conveyors" } },
        { "id": "r7", "reason": "our own belts", "agent": "claude-code", "publish": { "from": "conveyors", "library": "own_belts", "version": 1 } }
    ]);
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.library_version("sorting"), Some(2));
    assert_eq!(model.requests[6].publish, Some(crabsim_model::Publish { module: None, from: Some("conveyors".into()), library: "own_belts".into(), version: 1 }), "a draft can become a library of its own");
    assert_eq!(model.requests[0].publish, Some(crabsim_model::Publish { module: Some("routing".into()), from: None, library: "sorting".into(), version: 3 }));
    assert_eq!(model.requests[1].use_library, Some(crabsim_model::UseLibrary::new("conveyors", 4)));
    assert_eq!(model.requests[2].grant, Some(crabsim_model::Grant { library: "conveyors".into() }));
    assert_eq!(model.requests[5].discard_library_draft, Some(crabsim_model::DiscardLibraryDraft { library: "conveyors".into() }));
    assert_eq!(model.requests[3].publish, Some(crabsim_model::Publish { module: None, from: None, library: "conveyors".into(), version: 5 }), "a draft's publishing names no module");
    let mut answered = crabsim_model::UseLibrary::new("robots", 2);
    answered.versions.insert("conveyors".into(), crabsim_model::MeetingChoice::KeepAll);
    answered.versions.insert("pallets".into(), crabsim_model::MeetingChoice::Use(3));
    assert_eq!(model.requests[4].use_library, Some(answered), "a use_library entry answers where versions meet");
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert!(saved.contains("\"libraries\""), "{saved}");
    assert!(saved.contains("\"versions\": {\n"), "{saved}");

    file["libraries"] = json!({ "Sorting": 1, "fine": 0 });
    file["requests"][0]["publish"]["version"] = json!(0);
    file["requests"][1]["use_library"]["version"] = json!(0);
    file["requests"][2]["grant"]["library"] = json!("Conveyors");
    file["requests"][4]["use_library"]["versions"] = json!({ "conveyors": "both" });
    file["requests"][5]["discard_library_draft"] = json!({});
    file["requests"][6]["publish"] = json!({ "from": "own_belts", "library": "own_belts", "version": 1 });
    let problems = messages(&load(&file.to_string()).unwrap_err());
    assert_eq!(problems.len(), 8, "{problems:?}");
    file["requests"][6]["publish"]["from"] = json!("conveyors");
    assert!(problems.iter().any(|problem| problem.contains("a discard_library_draft entry has")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("`versions` answers where versions of a library meet")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("a grant entry has")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("a use_library entry has")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("`Sorting` isn't a library's name")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("library `fine` needs the version")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("a publish entry has")), "{problems:?}");

    // A use_library entry names a library by its name, as `libraries` does.
    file["libraries"] = json!({ "sorting": 2 });
    file["requests"][0]["publish"]["version"] = json!(3);
    file["requests"][1]["use_library"] = json!({ "library": "Conveyors", "version": 4 });
    file["requests"][2]["grant"]["library"] = json!("conveyors");
    file["requests"][4]["use_library"]["versions"] = json!({ "conveyors": 3 });
    file["requests"][5]["discard_library_draft"] = json!({ "library": "conveyors" });
    let problems = messages(&load(&file.to_string()).unwrap_err());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("a use_library entry has"), "{problems:?}");

    // A mistyped module is refused, never read as publishing the draft.
    file["requests"][1]["use_library"]["library"] = json!("conveyors");
    file["requests"][3]["publish"]["module"] = json!(3);
    let problems = messages(&load(&file.to_string()).unwrap_err());
    assert!(!problems.is_empty() && problems.iter().all(|problem| problem.contains("publish") || problem.contains("text")), "{problems:?}");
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

// Observers (ADR 0038, amended by issue 327): a table from attribute to function.

/// Every problem a file has, from reading or checking it.
fn problems_of(file: &Value) -> Vec<String> {
    match load(&file.to_string()) {
        Ok(model) => messages(&model.check()),
        Err(problems) => messages(&problems),
    }
}

/// A class of Stations, `Press`, observing `failed` and `mus`, with `Left` and `Right` made from it.
fn with_press_class() -> Value {
    let mut file = every_nth();
    file["classes"] = json!([
        { "name": "Press", "parent": "Station", "attributes": { "on_change": {
            "failed": { "function": "routing.watch", "with": {} },
            "blocked": { "function": "routing.watch" }
        } } }
    ]);
    file["instances"][2]["class"] = json!("Press");
    file["instances"][3]["class"] = json!("Press");
    file
}

#[test]
fn an_observer_is_a_table_read_and_written_back_the_same() {
    let mut file = with_press_class();
    file["instances"][2]["attributes"]["on_change"] = json!({ "blocked": "off", "state": { "function": "routing.pass" }, "mus": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00:00" } } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.check().is_empty(), "{:?}", model.check());
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(
        saved["instances"][2]["attributes"]["on_change"],
        json!({ "blocked": "off", "state": { "function": "routing.pass" }, "mus": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00:00" } } }),
        "rows keep their order, a call without `with` written without it"
    );
    assert_eq!(saved["classes"][0]["attributes"]["on_change"]["failed"], json!({ "function": "routing.watch" }));
}

#[test]
fn rows_add_up_along_the_classes_replaced_or_switched_off_by_attribute() {
    let mut file = with_press_class();
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Big press", "parent": "Press", "attributes": { "on_change": { "idle": { "function": "routing.watch" } } } }));
    file["instances"][2]["class"] = json!("Big press");
    file["instances"][2]["attributes"]["on_change"] = json!({ "failed": { "function": "routing.watch", "with": {} }, "blocked": "off", "mus": { "function": "routing.pass" } });
    let model = load(&file.to_string()).unwrap();
    let rows = model.observer_rows(2);
    let seen: Vec<(&str, crabsim_model::Applies, bool)> = rows.iter().map(|row| (row.attribute.as_str(), row.applies.clone(), row.call.is_some())).collect();
    use crabsim_model::Applies::{Inherited, Off, Own, Replaces};
    assert_eq!(
        seen,
        [("failed", Replaces("Press".into()), true), ("blocked", Off("Press".into()), false), ("idle", Inherited("Big press".into()), true), ("mus", Own, true)],
        "the farthest class's rows first, then the nearer's, then the instance's own"
    );
    let resolved = model.resolve(2).unwrap().attributes.on_change.unwrap();
    assert_eq!(resolved.rows.iter().map(|row| row.attribute.as_str()).collect::<Vec<_>>(), ["failed", "idle", "mus"], "what calls: `blocked` is switched off");
    // Right gets Press's rows as they are, and a row Press gains later reaches it.
    assert_eq!(model.observer_rows(3).iter().map(|row| row.attribute.as_str()).collect::<Vec<_>>(), ["failed", "blocked"]);
    let mut later = file.clone();
    later["classes"][0]["attributes"]["on_change"]["idle"] = json!({ "function": "routing.watch" });
    let later = load(&later.to_string()).unwrap();
    assert_eq!(later.observer_rows(3).iter().map(|row| row.attribute.as_str()).collect::<Vec<_>>(), ["failed", "blocked", "idle"]);
    // A class's rows against the classes above it.
    let big: Vec<(String, crabsim_model::Applies)> = model.class_observer_rows("Big press").into_iter().map(|row| (row.attribute, row.applies)).collect();
    assert_eq!(big, [("failed".to_string(), Inherited("Press".into())), ("blocked".to_string(), Inherited("Press".into())), ("idle".to_string(), Own)]);
}

#[test]
fn each_row_is_checked_where_it_is_written() {
    let mut file = with_press_class();
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Part", "parent": "MU", "attributes": {
        "mu_attributes": { "quality": { "type": "text", "default": "good" } },
        "on_change": { "quality": { "function": "routing.watch" }, "colour": { "function": "routing.watch" }, "failed": { "function": "routing.watch" } }
    } }));
    file["instances"][1]["attributes"]["on_change"] = json!({ "holding": { "function": "routing.watch" }, "stopped": { "function": "routing.watch" }, "capacity": { "function": "routing.watch" }, "queue": { "function": "routing.watch" }, "failed": "off" });
    file["instances"][2]["attributes"]["on_change"] = json!({ "blocked": "off", "mus": "on" });
    file["instances"][4]["attributes"]["on_change"] = json!({ "process_time": { "function": "routing.watch" }, "idle": { "function": "routing.watch" } });
    file["instances"][3]["attributes"]["on_change"] = json!({});
    let messages = problems_of(&file);
    for expected in [
        "/instances/1/attributes/on_change/holding \"Fork\": a Station is never holding, so it has no `holding` to observe",
        "/instances/1/attributes/on_change/stopped \"Fork\": a stop by hand reads as failed: observe `failed`, which turns at a failure, its repair and a stop by hand alike",
        "/instances/1/attributes/on_change/failed \"Fork\": none of its classes observes `failed`, so `off` has no row to switch off: leave it out",
        "/instances/2/attributes/on_change/mus \"Left\": a row is the function `mus` calls, such as {\"function\": \"<module>.<function>\", \"with\": {}}, or \"off\" to switch off a class's row on it",
        "/instances/4/attributes/on_change/process_time \"Drain\": a Drain has no attribute `process_time` to observe: it observes state, idle, receiving, failed, paused, mus",
    ] {
        assert!(messages.iter().any(|message| message == expected), "{expected}\n{messages:#?}");
    }
    let starts = |start: &str| messages.iter().any(|message| message.starts_with(start));
    assert!(starts("/instances/1/attributes/on_change/capacity \"Fork\": `capacity` can't change during a run yet, so it can't be observed"), "{messages:#?}");
    assert!(starts("/instances/1/attributes/on_change/queue \"Fork\": a Station has no attribute `queue` to observe"), "{messages:#?}");
    assert!(starts("/classes/1/attributes/on_change/colour \"Part\": the MU class has no attribute `colour`"), "{messages:#?}");
    assert!(starts("/classes/1/attributes/on_change/failed \"Part\": the MU class has no attribute `failed`: `failed` is an object's"), "{messages:#?}");
    assert!(starts("/instances/3/attributes/on_change \"Right\": `on_change` has no rows"), "{messages:#?}");
    assert!(!messages.iter().any(|message| message.contains("/on_change/quality") || message.contains("/instances/4/attributes/on_change/idle") || message.contains("/instances/2/attributes/on_change/blocked")), "the rest fit: {messages:#?}");
}

#[test]
fn the_first_form_is_refused_with_the_table_it_would_be() {
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "lines.react", "with": { "group": "F03" } }, "when": ["state in failed, blocked", "mus >= 3"] });
    let messages = problems_of(&file);
    assert_eq!(messages.len(), 1, "{messages:#?}");
    assert!(messages[0].starts_with("/instances/2/attributes/on_change \"Left\": this observer is in its first form, `code` with `when`, which crabsim no longer reads"), "{}", messages[0]);
    let table = r#"{"failed":{"function":"lines.react","with":{"group":"F03"}},"blocked":{"function":"lines.react","with":{"group":"F03"}},"mus":{"function":"lines.react","with":{"group":"F03"}}}"#;
    assert!(messages[0].contains(table), "the attributes it watched, each a row: {}", messages[0]);
    // Without `when` it watched every value.
    file["instances"][2]["attributes"]["on_change"] = json!({ "code": { "function": "lines.react" } });
    assert!(problems_of(&file)[0].contains(r#"{"state":{"function":"lines.react"},"mus":{"function":"lines.react"}}"#));
}

#[test]
fn a_read_only_attribute_is_never_set() {
    let mut file = every_nth();
    file["instances"][2]["attributes"]["failed"] = json!(true);
    file["instances"][3]["attributes"]["mus"] = json!(3);
    let messages = problems_of(&file);
    assert!(messages.iter().any(|message| message.starts_with("/instances/2/attributes/failed \"Left\": `failed` is read-only: whether an object is failed changes as the run goes") && message.contains("\"on_change\": {\"failed\"")), "{messages:#?}");
    assert!(messages.iter().any(|message| message.starts_with("/instances/3/attributes/mus \"Right\": `mus` is read-only: the MUs an object holds")), "{messages:#?}");
}

#[test]
fn a_rows_function_takes_the_change_its_attribute_gives() {
    let folder = folder("observer-types");
    let mut file = with_press_class();
    file["instances"][2]["attributes"]["on_change"] = json!({ "mus": { "function": "routing.watch" }, "state": { "function": "routing.pass" } });
    file["instances"][1]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.watch" } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.check().is_empty(), "{:?}", model.check());
    let (library, problems) = model.load_code(&folder, None);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        messages(&model.code_problems(&library)),
        [
            "/instances/1/attributes/on_entry/code/function \"Fork\": `routing.watch` takes a Change<Bool>, which only an observer's row gives: call it from a row of `on_change`",
            "/instances/2/attributes/on_change/mus/function \"Left\": `routing.watch` takes a Change<Bool>, but the row's attribute gives a Change<Int>: a row's function observes a value of its attribute's type",
            "/instances/2/attributes/on_change/state/function \"Left\": `routing.pass` takes no change, so it can't be an observer's: the row's attribute gives a Change<State>, which the function declares as a parameter, such as `change: Change<State>`",
        ]
    );
}

#[test]
fn a_form_learns_what_a_row_can_observe() {
    let mut file = every_nth();
    file["classes"] = json!([{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "quality": { "type": "text", "default": "good" }, "order": { "type": "int" } } } }]);
    let model = load(&file.to_string()).unwrap();
    use crabsim_model::Type;
    let station: Vec<(String, Type)> = model.observable_attributes("Station");
    let names: Vec<&str> = station.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["state", "busy", "loading", "unloading", "blocked", "idle", "receiving", "failed", "paused", "mus", "process_time"]);
    assert_eq!(station.iter().map(|(_, change)| change.clone()).collect::<Vec<_>>()[..2], [Type::state(), Type::Bool]);
    assert_eq!(station.last().map(|(_, change)| change), Some(&Type::Time));
    assert_eq!(model.observable_attributes("Buffer")[1].0, "holding");
    assert_eq!(model.observable_attributes("Part"), [("quality".to_string(), Type::String), ("order".to_string(), Type::Int)], "in declaring order");
    assert_eq!(model.observer_row_problem("Station", "failed"), None);
    assert_eq!(model.observer_row_problem("Drain", "busy").as_deref(), Some("a Drain is never busy, so it has no `busy` to observe"));
    assert_eq!(model.observer_row_problem("Buffer", "busy").as_deref(), Some("a Buffer is never busy: a Buffer with MUs in it is holding, so it has no `busy` to observe"));
    assert!(model.observer_row_problem("Part", "colour").is_some());
    assert_eq!(model.observer_row_problem("Nowhere", "mus"), None, "a class that isn't there has nothing to fit");
    // A breakpoint on one row names its attribute as the engine observes it.
    use crabsim::{rules::StateName, Observed};
    assert_eq!(model.observed("Station", "failed"), Some(Observed::Is(StateName::Failed)));
    assert_eq!(model.observed("Buffer", "holding"), Some(Observed::Is(StateName::Busy)), "a Buffer's holding is the engine's busy");
    assert_eq!(model.observed("Station", "process_time"), Some(Observed::ProcessTime));
    assert!(matches!(model.observed("Part", "order"), Some(Observed::Attribute(_))));
    assert_eq!(model.observed("Drain", "process_time"), None, "a Drain has none to observe");
}

#[test]
fn an_observer_runs_with_its_code() {
    let folder = folder("observer");
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "busy": { "function": "routing.watch" } });
    let model = load(&file.to_string()).unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = lines.clone();
    let options = Options { log: Some(std::sync::Arc::new(move |line: &crabsim_model::crabsim_code::LogLine| sink.lock().unwrap().push(line.to_string()))), ..Options::default() };
    let mut run = model.to_description_in(&folder, None, options).unwrap().build(0);
    run.init().unwrap();
    run.advance_to(secs(600)).unwrap();
    let lines = lines.lock().unwrap();
    let observed: Vec<&String> = lines.iter().filter(|line| line.contains("Left")).collect();
    assert!(observed.iter().any(|line| line.contains("turned from false to true")) && observed.iter().any(|line| line.contains("turned from true to false")), "Left turns busy and back at least once in 10 minutes: {lines:?}");
}

#[test]
fn an_observers_call_is_worded_as_its_attribute_is_written() {
    use crabsim::{Observed, Value};
    use crabsim::rules::StateName;
    let mut file = every_nth();
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Store", "class": "Buffer" }));
    let names = load(&file.to_string()).unwrap().decision_names();
    let words = |object: u32, attribute: Observed, old: Value, new: Value| {
        let words = names.change(object, attribute, &old, &new);
        (words.attribute, words.old, words.new)
    };
    let owned = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert_eq!(words(2, Observed::State, Value::State(StateName::Busy), Value::State(StateName::Failed)), owned("state", "busy", "failed"));
    assert_eq!(words(2, Observed::Is(StateName::Failed), Value::Bool(false), Value::Bool(true)), owned("failed", "false", "true"));
    assert_eq!(words(5, Observed::Is(StateName::Busy), Value::Bool(true), Value::Bool(false)), owned("holding", "true", "false"), "a Buffer is holding");
    assert_eq!(words(2, Observed::Mus, Value::Int(0), Value::Int(1)), owned("mus", "0", "1"));
    assert_eq!(words(2, Observed::ProcessTime, Value::Time(secs(90)), Value::Time(secs(30))), owned("process_time", "00:01:30", "00:00:30"));
}

#[test]
fn a_module_built_before_observers_cant_be_an_observers() {
    let folder = folder("old-module");
    built_before(&folder, 1);
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_change"] = json!({ "failed": { "function": "routing.watch" } });
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.additions_needed(), [("routing".to_string(), 2)].into());
    let problems = model.to_description_in(&folder, None, Options::default()).err().expect("refused");
    assert_eq!(
        messages(&problems),
        ["/instances/2/attributes/on_change/failed/function \"Left\": code module `routing` was built before crabsim's observers gave old and new values, so its functions can't be an observer's: build it again against this crabsim's crabsim-guest (build_code)"]
    );
    // Its other hooks run as ever.
    let mut file = every_nth();
    file["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.pass" } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.additions_needed().is_empty());
    assert!(model.to_description_in(&folder, None, Options::default()).is_ok());
    // A process time needs a later one still, on a class as on an instance.
    file["instances"][2]["attributes"]["on_change"] = json!({ "failed": { "function": "routing.watch" } });
    file["classes"] = json!([{ "name": "Timed", "parent": "Station", "attributes": { "process_time": { "code": { "function": "routing.own_time" }, "default": "5" } } }]);
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.additions_needed(), [("routing".to_string(), 3)].into());
}

#[test]
fn an_import_library_entry_is_read_written_back_and_refused_at_each_field() {
    let mut file = every_nth();
    file["requests"] = json!([{ "id": "r1", "reason": "robots", "agent": "claude-code", "import_library": {
        "file": "robots-v2.crablib",
        "clashes": [{ "choice": "replace", "version": 3, "library": "conveyors" }, { "library": "pallets", "version": 1, "choice": "use_existing" }]
    } }]);
    let model = load(&file.to_string()).unwrap();
    let import = model.requests[0].import_library.clone().unwrap();
    assert_eq!(import.file, "robots-v2.crablib");
    assert_eq!(import.clashes[0], crabsim_model::ClashChoice { library: "conveyors".into(), version: 3, choice: crabsim_model::ClashAnswer::Replace });
    assert_eq!(import.clashes[1].choice, crabsim_model::ClashAnswer::UseExisting);
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert!(saved.contains(r#""library": "conveyors",
            "version": 3,
            "choice": "replace""#), "keys in order: {saved}");

    let refused = |entry: serde_json::Value| {
        let mut file = file.clone();
        file["requests"][0]["import_library"] = entry;
        load(&file.to_string()).unwrap_err().into_iter().map(|problem| format!("{} {}", problem.pointer, problem.message)).collect::<Vec<_>>()
    };
    let clash = |clash: serde_json::Value| refused(json!({ "file": "robots-v2.crablib", "clashes": [clash] }));
    let zero = clash(json!({ "library": "conveyors", "version": 0, "choice": "replace" }));
    assert!(zero.len() == 1 && zero[0].starts_with("/requests/0/import_library/clashes/0/version a clash's `version` is a whole number from 1"), "{zero:?}");
    let choice = clash(json!({ "library": "conveyors", "version": 3, "choice": "both" }));
    assert!(choice.len() == 1 && choice[0].starts_with("/requests/0/import_library/clashes/0/choice a clash's `choice` is `keep_both`"), "{choice:?}");
    let misspelt = clash(json!({ "library": "conveyors", "version": 3, "choise": "replace" }));
    assert!(misspelt.iter().any(|problem| problem.contains("choise") && problem.contains("choice")), "{misspelt:?}");
    let twice = refused(json!({ "file": "x.crablib", "clashes": [{ "library": "conveyors", "version": 3, "choice": "replace" }, { "library": "conveyors", "version": 3, "choice": "keep_both" }] }));
    assert!(twice.len() == 1 && twice[0].contains("`conveyors` version 3 is answered already"), "{twice:?}");
    let not_a_list = refused(json!({ "file": "x.crablib", "clashes": { "conveyors": "replace" } }));
    assert!(not_a_list.len() == 1 && not_a_list[0].contains("`clashes` should be a list"), "{not_a_list:?}");
    let no_file = refused(json!({ "clashes": [] }));
    assert!(no_file.len() == 1 && no_file[0].contains("an import_library entry has `file`"), "{no_file:?}");
}

#[test]
fn renaming_an_instance_renames_it_in_the_values_of_parameters_that_take_an_object() {
    use crabsim_model::{rename_in_file_with, LibraryNames, NotRenamed, Renamed};
    let folder = folder("renamed");
    let mut file = every_nth();
    // An object by that name in every place a call is written, and once where a number belongs.
    let with = json!({ "drain": "Drain", "every": "Drain" });
    let report = json!({ "function": "routing.report", "with": with });
    let hook = json!({ "code": report });
    file["instances"][2]["attributes"]["on_entry"] = hook.clone();
    file["instances"][2]["attributes"]["on_exit"] = hook.clone();
    file["instances"][2]["attributes"]["process_time"] = json!({ "code": report, "default": "4" });
    file["instances"][2]["attributes"]["distribution"] = json!({ "code": report, "default": "round_robin" });
    file["instances"][2]["attributes"]["on_change"] = json!({ "failed": report, "busy": "off" });
    file["classes"] = json!([{ "name": "Drain", "parent": "Station", "attributes": { "on_entry": hook } }]);
    let names = |model_path: Option<&str>| LibraryNames { code: Some(load(&every_nth().to_string()).unwrap().code_files(&folder, model_path)), ..LibraryNames::default() };
    let given = file.to_string().matches(r#""drain":"Drain""#).count();
    assert_eq!(given, 7);
    let mut renamed = file.clone();
    assert_eq!(rename_in_file_with(&mut renamed, Renamed::Instance, "Drain", "Shipping", &names(None)), []);
    assert_eq!(renamed.to_string().matches(r#""drain":"Shipping""#).count(), given, "{renamed:#}");
    assert_eq!(renamed.to_string().matches(r#""every":"Drain""#).count(), given - 1, "a time is no object: {renamed:#}");
    // A class's name is never what a parameter holds.
    let mut class = file.clone();
    assert_eq!(rename_in_file_with(&mut class, Renamed::Class, "Drain", "Shipping", &names(None)), []);
    assert_eq!(class.to_string().matches(r#""drain":"Drain""#).count(), given, "{class:#}");

    // The model's own module comes before the shared one.
    std::fs::create_dir_all(folder.join("code/models/line")).unwrap();
    std::fs::rename(folder.join("code/routing.wasm"), folder.join("code/models/line/routing.wasm")).unwrap();
    let mut renamed = every_nth();
    assert_eq!(rename_in_file_with(&mut renamed, Renamed::Instance, "Left", "Line A", &names(Some("line.json"))), []);
    assert_eq!(renamed["instances"][1]["attributes"]["distribution"]["code"]["with"], json!({ "n": 3, "left": "Line A", "right": "Right" }));
    assert!(load(&renamed.to_string()).unwrap().to_description_in(&folder, Some("line.json"), Options::default()).is_ok());

    // Without a module that says what a parameter takes, the value is left and given back.
    let mut renamed = every_nth();
    renamed["hooks"]["after_init"]["code"]["with"]["odd"] = json!("Drain");
    let odd = NotRenamed { pointer: "/hooks/after_init/code/with/odd".into(), text: "Drain".into() };
    assert_eq!(rename_in_file_with(&mut renamed.clone(), Renamed::Instance, "Drain", "Shipping", &names(Some("line.json"))), [odd], "a parameter the function doesn't have");
    let left = NotRenamed { pointer: "/instances/1/attributes/distribution/code/with/left".into(), text: "Left".into() };
    assert_eq!(rename_in_file_with(&mut renamed, Renamed::Instance, "Left", "Line A", &names(None)), std::slice::from_ref(&left), "no such module");
    assert_eq!(renamed.pointer(&left.pointer), Some(&json!("Left")));
    std::fs::write(folder.join("code/routing.wasm"), "no module").unwrap();
    assert_eq!(rename_in_file_with(&mut every_nth(), Renamed::Instance, "Left", "Line A", &names(None)), [left]);
}
