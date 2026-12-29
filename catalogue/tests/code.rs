//! User code in the catalogue (spec issue 156, PR 3a), through `call(name, JSON)` as an agent
//! calls it: the modules in `code/` (`get_code`), code in validate_model, describe_model and
//! query_model, module hashes on runs, and how a run's code performed (`get_performance`).

mod common;

use common::{assert_fits_its_schema, Setup};
use serde_json::{json, Value};

fn repository() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// A models folder with the routing example's model, and its module and sources in `code/`.
fn with_routing(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.folder.write("every-nth.json", &std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap());
    std::fs::create_dir_all(setup.folder.join("code/routing/src")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/routing.wasm")).unwrap();
    std::fs::copy(repository().join("code-examples/routing/src/lib.rs"), setup.folder.join("code/routing/src/lib.rs")).unwrap();
    std::fs::copy(repository().join("code-examples/routing/Cargo.toml"), setup.folder.join("code/routing/Cargo.toml")).unwrap();
    // A build's output beside the sources isn't one of them.
    std::fs::create_dir_all(setup.folder.join("code/routing/target/release")).unwrap();
    setup.folder.write("code/routing/target/release/routing.wasm", "not listed");
    setup
}

#[test]
fn get_code_lists_each_module_with_its_hash_functions_and_sources() {
    let setup = with_routing("get-code");
    let output = setup.ok("get_code", json!({}));
    assert_fits_its_schema(&setup.catalogue, "get_code", &output);
    let modules = output["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 1, "{output}");
    let routing = &modules[0];
    assert_eq!(routing["module"], "routing");
    assert_eq!(routing["hash"].as_str().unwrap().len(), 64, "SHA-256 in hex");
    let every_nth = routing["functions"].as_array().unwrap().iter().find(|function| function["function"] == "routing.every_nth").expect("every_nth is declared");
    assert_eq!(every_nth["parameters"], json!(["n: Int", "left: Object", "right: Object"]));
    // What each gives back says where it fits (ADR 0044): nothing is said of one that only acts.
    let gives = |name: &str| {
        let functions = routing["functions"].as_array().unwrap();
        functions.iter().find(|function| function["function"] == format!("routing.{name}")).unwrap_or_else(|| panic!("no {name}"))["gives"].clone()
    };
    assert_eq!((gives("every_nth"), gives("with_setup"), gives("report")), (json!("Answer"), json!("Time"), serde_json::Value::Null));
    assert_eq!(routing["sources"], json!(["Cargo.toml", "src/lib.rs"]), "target is left out");

    // One module, and a source file's text, from a line.
    let one = setup.ok("get_code", json!({ "module": "routing" }));
    assert_eq!(one["modules"][0]["module"], "routing");
    let source = setup.ok("get_code", json!({ "module": "routing", "file": "src/lib.rs" }));
    let text = source["source"]["text"].as_str().unwrap();
    assert!(text.contains("every_nth"), "{text}");
    let later = setup.ok("get_code", json!({ "module": "routing", "file": "src/lib.rs", "from_line": 3 }));
    let first_lines: Vec<&str> = text.lines().skip(2).take(3).collect();
    assert_eq!(later["source"]["text"].as_str().unwrap().lines().take(3).collect::<Vec<_>>(), first_lines);
}

#[test]
fn get_code_refuses_what_isnt_a_module_or_its_file() {
    let setup = with_routing("get-code-refused");
    assert_eq!(setup.err("get_code", json!({ "module": "missing" }))["kind"], "not_found");
    assert_eq!(setup.err("get_code", json!({ "module": "../code" }))["kind"], "invalid_input");
    assert_eq!(setup.err("get_code", json!({ "file": "src/lib.rs" }))["kind"], "invalid_input");
    assert_eq!(setup.err("get_code", json!({ "module": "routing", "file": "src/missing.rs" }))["kind"], "not_found");
    // Nothing outside the module's folder is reached.
    for file in ["../../every-nth.json", "../../../outside.txt"] {
        assert_eq!(setup.err("get_code", json!({ "module": "routing", "file": file }))["kind"], "outside_models_folder", "{file}");
    }

    // A module that can't be loaded says why.
    setup.folder.write("code/broken.wasm", "not WebAssembly");
    let broken = setup.ok("get_code", json!({ "module": "broken" }));
    assert!(broken["modules"][0]["problem"].as_str().unwrap().contains("WebAssembly"), "{broken}");
    assert!(broken["modules"][0].get("hash").is_none());
}

#[test]
fn validate_model_finds_problems_in_the_code_as_a_run_would() {
    let setup = Setup::new("validate-code");
    setup.folder.write("every-nth.json", &std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap());
    let missing = setup.ok("validate_model", json!({ "path": "every-nth.json" }));
    assert_eq!(missing["valid"], false, "the module isn't in code/ yet: {missing}");
    assert_eq!(missing["problems"][0]["pointer"], "/instances/1/attributes/distribution/code/function");
    // list_models counts them as validate_model does (spec issue 353), for the window's list.
    let listed = setup.ok("list_models", json!({ "with_problems": true }));
    assert_eq!(listed["problems"][0]["problems"], missing["problems"].as_array().unwrap().len(), "{listed}");

    std::fs::create_dir_all(setup.folder.join("code")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/routing.wasm")).unwrap();
    assert_eq!(setup.ok("validate_model", json!({ "path": "every-nth.json" }))["valid"], true);
    assert_eq!(setup.ok("list_models", json!({ "with_problems": true }))["problems"][0]["problems"], 0);

    // A parameter that doesn't fit, where it is written.
    let text = setup.folder.read("every-nth.json").replace("\"n\": 3", "\"n\": \"three\"");
    let wrong = setup.ok("validate_model", json!({ "text": text }));
    assert_eq!(wrong["valid"], false, "{wrong}");
    assert_eq!(wrong["problems"][0]["pointer"], "/instances/1/attributes/distribution/code/with/n");
}

#[test]
fn describe_and_query_model_say_where_code_decides() {
    let setup = with_routing("describe-code");
    let described = setup.ok("describe_model", json!({ "path": "every-nth.json" }));
    assert_fits_its_schema(&setup.catalogue, "describe_model", &described);
    assert_eq!(described["code"]["modules"], json!(["routing"]));
    assert_eq!(described["code"]["distributions"]["names"], json!(["Fork"]));
    assert_eq!(described["code"]["model_hooks"], json!(["after_init"]));
    // A model without code has no such part.
    setup.folder.write("plain.json", &common::demo_text());
    assert!(setup.ok("describe_model", json!({ "path": "plain.json" })).get("code").is_none());

    let fork = setup.ok("query_model", json!({ "path": "every-nth.json", "query": { "kind": "distribution", "name": "Fork" } }));
    assert_eq!(fork["strategy"], "code", "{fork}");
    assert_eq!(fork["code"], "routing.every_nth");
    assert_eq!(fork["successors"].as_array().unwrap().len(), 2, "either successor can be chosen");
}

#[test]
fn a_run_records_its_modules_and_how_its_code_performed() {
    let setup = with_routing("performance");
    let hash = setup.ok("get_code", json!({ "module": "routing" }))["modules"][0]["hash"].clone();
    let run = setup.start(json!({ "model": "every-nth.json", "length": "4:00:00", "observations": 2 }));
    let status = setup.finished(&run);
    assert_eq!(status["state"], "done");
    assert!(status["code_share"].as_f64().unwrap() > 0.0, "{status}");

    let modules = setup.ok("query_results", json!({ "sql": format!("SELECT module, hash FROM code_modules WHERE run = '{run}'") }));
    assert_eq!(modules["rows"], json!([["routing", hash]]));

    // The engine's own part, one row per observation, with what the observation ran.
    let engine = setup.ok(
        "query_results",
        json!({ "sql": format!("SELECT p.events = o.events, p.simulated_s, p.wall_time_s <= o.wall_time_s FROM performance p JOIN observations o ON o.run = p.run AND o.number = p.observation WHERE p.run = '{run}' AND p.part = 'engine' ORDER BY p.observation") }),
    );
    assert_eq!(engine["rows"], json!([[1, 14400.0, 1], [1, 14400.0, 1]]));

    // The distribution is asked once for each MU the Fork passes on, and the report every hour.
    let calls = setup.ok(
        "query_results",
        json!({ "sql": format!("SELECT p.function, p.object, p.calls, p.fuel > 0, s.value FROM performance p LEFT JOIN statistics s ON s.run = p.run AND s.observation = p.observation AND s.object = 'Fork' AND s.statistic = 'mus_out' WHERE p.run = '{run}' AND p.part = 'code' AND p.observation = 1 ORDER BY p.function") }),
    );
    let rows = calls["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{calls}");
    let distribution = rows.iter().find(|row| row[0] == "routing.every_nth").expect("the distribution ran");
    assert_eq!(distribution[1], "Fork");
    let (asked, passed_on) = (distribution[2].as_f64().unwrap(), distribution[4].as_f64().unwrap());
    assert!(asked >= passed_on && asked <= passed_on + 1.0, "asked {asked} times for {passed_on} MUs");
    assert_eq!(distribution[3], 1, "it burnt fuel");
    let report = rows.iter().find(|row| row[0] == "routing.report").expect("the report ran");
    assert!(report[1].is_null(), "the model's own hook has no object");
    assert_eq!(report[2], 5, "after Init, then every hour of 4 hours: {report}");

    let performance = setup.ok("get_performance", json!({ "run": run }));
    assert_fits_its_schema(&setup.catalogue, "get_performance", &performance);
    assert_eq!(performance["observations"], 2);
    assert_eq!(performance["modules"], json!([{ "module": "routing", "hash": hash }]));
    assert!(performance["engine"]["events"].as_u64().unwrap() > 0);
    let share = performance["code_share"].as_f64().unwrap();
    assert!(share > 0.0 && share < 1.0, "{performance}");
    let functions = performance["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 2);
    let every_nth = functions.iter().find(|function| function["function"] == "routing.every_nth").unwrap();
    assert_eq!(every_nth["calls"].as_f64().unwrap(), asked + rows_of_second(&setup, &run), "summed over both observations");

    // Forgetting the run forgets these too.
    setup.ok("forget_run", json!({ "run": run }));
    let left = setup.ok("query_results", json!({ "sql": "SELECT (SELECT count(*) FROM performance) + (SELECT count(*) FROM code_modules)" }));
    assert_eq!(left["rows"], json!([[0]]));
}

#[test]
fn a_timer_firing_often_for_the_models_events_is_a_finding() {
    let setup = with_routing("timer-finding");
    // Hourly, the report fires once in thousands of the model's events: no finding.
    let hourly = setup.start(json!({ "model": "every-nth.json", "length": "4:00:00", "observations": 1 }));
    setup.finished(&hourly);
    assert!(setup.ok("run_results", json!({ "run": hourly })).get("findings").is_none());
    assert!(setup.ok("get_performance", json!({ "run": hourly })).get("timers").is_none());

    // Every second, as code polling for a change would.
    let polling = setup.folder.read("every-nth.json").replace("\"every\": \"1:00:00\"", "\"every\": \"0:00:01\"");
    setup.folder.write("every-nth.json", &polling);
    let run = setup.start(json!({ "model": "every-nth.json", "length": "4:00:00", "observations": 2 }));
    setup.finished(&run);
    let results = setup.ok("run_results", json!({ "run": run }));
    assert_fits_its_schema(&setup.catalogue, "run_results", &results);
    let findings = results["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{results}");
    let timer = &findings[0];
    assert_eq!(timer["kind"], "timer");
    assert_eq!(timer["function"], "routing.report");
    assert_eq!((timer["observation"].clone(), timer["found_in"].clone(), timer["of_observations"].clone()), (json!(1), json!(2), json!(2)));
    assert_eq!(timer["calls"], 14_401, "after Init, then every second of 4 hours");
    assert!(timer["events"].as_u64().unwrap() < 14_401 * 200, "{timer}");
    assert!(timer.get("objects").is_none() && timer.get("mus").is_none(), "{timer}");
    let says = timer["says"].as_str().unwrap();
    assert!(says.starts_with("timer in 2 of 2 observations: routing.report was called back 14401 times"), "{says}");
    assert!(says.contains("the model's other events") && says.contains("act in a hook where it changes instead"), "{says}");

    let performance = setup.ok("get_performance", json!({ "run": run }));
    assert_fits_its_schema(&setup.catalogue, "get_performance", &performance);
    assert_eq!(performance["timers"], json!([timer]), "the same note");
}

/// The distribution's calls in observation 2.
fn rows_of_second(setup: &Setup, run: &str) -> f64 {
    let rows = setup.ok("query_results", json!({ "sql": format!("SELECT calls FROM performance WHERE run = '{run}' AND observation = 2 AND function = 'routing.every_nth'") }));
    rows["rows"][0][0].as_f64().unwrap()
}

#[test]
fn a_run_asked_to_keeps_its_codes_log_lines() {
    let setup = with_routing("log-lines");
    let hash = setup.ok("get_code", json!({ "module": "routing" }))["modules"][0]["hash"].clone();
    let quiet = setup.start(json!({ "model": "every-nth.json", "length": "2:00:00", "observations": 1 }));
    setup.finished(&quiet);
    let kept = |run: &str| setup.ok("query_results", json!({ "sql": format!("SELECT observation, time_s, object, function, module_hash, message FROM log_lines WHERE run = '{run}' ORDER BY observation, time_s") }))["rows"].clone();
    assert_eq!(kept(&quiet), json!([]), "only when asked");

    let logged = setup.start(json!({ "model": "every-nth.json", "length": "2:00:00", "observations": 2, "code_log": true }));
    setup.finished(&logged);
    let rows = kept(&logged);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 6, "the report after Init and every hour, in each observation: {rows:?}");
    assert_eq!(rows[0], json!([1, 0.0, null, "routing.report", hash, "Drain has taken 0 MUs"]));
    assert_eq!(rows[2][1], 7200.0);
    assert_eq!(rows[3][0], 2);
}

#[test]
fn a_model_without_code_has_only_the_engines_part() {
    let setup = Setup::new("performance-plain");
    setup.folder.write("demo.json", &common::demo_text());
    let run = setup.start(json!({ "model": "demo.json", "length": "1:00:00", "observations": 1 }));
    setup.finished(&run);
    let performance = setup.ok("get_performance", json!({ "run": run }));
    assert_eq!(performance["code_share"], 0.0);
    assert!(performance.get("functions").is_none() && performance.get("modules").is_none(), "{performance}");
    assert!(performance["engine"]["events_per_second"].as_f64().unwrap() > 0.0);
    assert_eq!(setup.err("get_performance", json!({ "run": "run-99" }))["kind"], "not_found");
}

#[test]
fn a_store_of_the_tenth_version_gains_the_tables_for_code() {
    let setup = Setup::new("version-10");
    setup.folder.write("demo.json", &common::demo_text());
    let run = setup.start(json!({ "model": "demo.json", "length": "0:10:00", "observations": 1 }));
    setup.finished(&run);
    drop(setup.catalogue);
    {
        let store = rusqlite::Connection::open(setup.folder.join(".crabsim/results.sqlite")).unwrap();
        store.execute_batch("DROP TABLE code_modules; DROP TABLE performance; DROP TABLE log_lines; DROP TABLE files_read; DROP TABLE file_contents; DROP TABLE files_written; PRAGMA user_version = 10;").unwrap();
    }
    let catalogue = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&setup.folder.path, crabsim_catalogue::Source::Mcp)).unwrap();
    let version = catalogue.call("query_results", json!({ "sql": "SELECT user_version FROM pragma_user_version" })).unwrap();
    assert_eq!(version["rows"][0][0], 18);
    // A run from before has no figures of its own.
    let performance = catalogue.call("get_performance", json!({ "run": run })).unwrap();
    assert_eq!(performance["observations"], 0, "{performance}");
    assert_eq!(catalogue.call("run_status", json!({ "run": run })).unwrap().get("code_share"), None);
}

#[test]
fn renaming_an_object_reaches_the_values_code_is_given_and_says_where_it_couldnt() {
    let setup = with_routing("code-rename");
    setup.ok("adopt_model", json!({ "path": "every-nth.json" }));
    let renamed = setup.ok("rename_instance", json!({ "path": "every-nth.json", "name": "Left", "to": "Line A" }));
    assert_eq!((&renamed["valid"], renamed.get("not_renamed")), (&json!(true), None), "{renamed}");
    let with = |setup: &Setup| serde_json::from_str::<Value>(&setup.folder.read("every-nth.json")).unwrap()["instances"][1]["attributes"]["distribution"]["code"]["with"].clone();
    assert_eq!(with(&setup), json!({ "n": 3, "left": "Line A", "right": "Right" }));
    assert_eq!(setup.ok("validate_model", json!({ "path": "every-nth.json" }))["valid"], true);

    std::fs::remove_file(setup.folder.join("code/routing.wasm")).unwrap();
    let renamed = setup.ok("rename_instance", json!({ "path": "every-nth.json", "name": "Right", "to": "Line B" }));
    assert_eq!(renamed["not_renamed"], json!([{ "pointer": "/instances/1/attributes/distribution/code/with/right", "text": "Right" }]), "{renamed}");
    assert_eq!(with(&setup), json!({ "n": 3, "left": "Line A", "right": "Right" }));
    // A line of commands says it too: its problems don't count what is wrong with code.
    let renamed = setup.ok("run_commands", json!({ "path": "every-nth.json", "commands": "rename Line A to Line C" }));
    assert_eq!(renamed["not_renamed"], json!([{ "pointer": "/instances/1/attributes/distribution/code/with/left", "text": "Line A" }]), "{renamed}");
}

#[test]
fn a_variant_that_renames_an_object_finds_the_models_own_code() {
    let setup = with_routing("code-rename-variant");
    std::fs::create_dir_all(setup.folder.join("code/models/every-nth")).unwrap();
    std::fs::rename(setup.folder.join("code/routing.wasm"), setup.folder.join("code/models/every-nth/routing.wasm")).unwrap();
    setup.ok("adopt_model", json!({ "path": "every-nth.json" }));
    setup.ok("start_run", json!({ "model": "every-nth.json", "length": "600", "label": "as it is", "variants": [{ "label": "renamed", "commands": "rename Left to Line A" }] }));
}
