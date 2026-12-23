//! Findings (ADR 0030, amended 2026-12-08, spec issue 253), through `call(name, JSON)`: a run that
//! ends in a gridlock says so in `run_results`, a check and `get_status`, naming the objects, the
//! MUs they hold and when it began; a run that doesn't says nothing.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

/// A Source every second into Press A, which passes to Press B, which passes back to Press A:
/// once each holds an MU, they wait for each other for good. With `outlet`, Press B sends to a
/// Drain instead, and nothing jams.
fn model(outlet: bool) -> String {
    let back = if outlet { "Out" } else { "Press A" };
    json!({
        "format_version": 3,
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "1" } },
            { "name": "Press A", "class": "Station", "attributes": { "process_time": "2" } },
            { "name": "Press B", "class": "Station", "attributes": { "process_time": "3" } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press A", "exit": 1, "entrance": 1 },
            { "from": "Press A", "to": "Press B", "exit": 1, "entrance": 1 },
            { "from": "Press B", "to": back, "exit": 1, "entrance": if outlet { 1 } else { 2 } }
        ],
        "expectations": [{ "id": "e1", "text": "In.mus_out since start >= 1" }]
    })
    .to_string()
}

fn folder(name: &str, outlet: bool) -> (TempFolder, Catalogue) {
    let folder = TempFolder::new(name);
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model(outlet) })).unwrap();
    (folder, user)
}

fn run(user: &Catalogue, observations: u32) -> Value {
    let started = user.call("start_run", json!({ "model": "line.json", "length": "1h", "observations": observations, "seed": 3 })).unwrap();
    user.wait_for_runs();
    let results = user.call("run_results", json!({ "run": started["run"] })).unwrap();
    common::assert_fits_its_schema(user, "run_results", &results);
    results
}

#[test]
fn a_run_ending_in_a_gridlock_names_its_objects_the_mus_they_hold_and_when_it_began() {
    let (_folder, user) = folder("findings-gridlock", false);

    let results = run(&user, 3);

    let findings = results["findings"].as_array().unwrap_or_else(|| panic!("no findings in {results:#}"));
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let finding = &findings[0];
    assert_eq!(finding["kind"], "gridlock");
    assert_eq!(finding["objects"], json!(["Press A", "Press B"]));
    assert_eq!(finding["found_in"], 3);
    assert_eq!(finding["of_observations"], 3);
    assert_eq!(finding["observation"], 1);
    assert_eq!(finding["mus"].as_array().unwrap().len(), 2);
    assert!(finding["began"].as_str().is_some_and(|began| !began.is_empty()), "{finding:#}");
    let says = finding["says"].as_str().unwrap();
    assert!(says.contains("Press A > Press B > Press A"), "{says}");
    assert!(says.contains("3 of 3 observations"), "{says}");
    // Its own table in the store.
    let sql = format!("SELECT kind, objects FROM findings WHERE run = '{}' ORDER BY observation", results["run"].as_str().unwrap());
    let rows = user.call("query_results", json!({ "sql": sql })).unwrap();
    assert_eq!(rows["rows"].as_array().unwrap().len(), 3);
    assert_eq!(rows["rows"][0], json!(["gridlock", "[\"Press A\",\"Press B\"]"]));
}

#[test]
fn a_run_without_a_gridlock_has_no_findings() {
    let (_folder, user) = folder("findings-none", true);

    let results = run(&user, 1);

    assert!(results.get("findings").is_none(), "{results:#}");
}

#[test]
fn a_check_whose_lines_are_all_met_still_names_the_gridlock_it_found_before_saying_all_is_met() {
    let (_folder, user) = folder("findings-check", false);

    let checked = user.call("run_scenarios", json!({ "path": "line.json", "wait": 60, "full": true })).unwrap();
    common::assert_fits_its_schema(&user, "run_scenarios", &checked);
    let status = user.call("get_status", json!({ "path": "line.json" })).unwrap();

    assert_eq!(status["summary"], "1 of 1 scenario met", "a finding is no verdict: {status:#}");
    assert_eq!(status["scenarios"][0]["findings"][0]["objects"], json!(["Press A", "Press B"]));
    assert_eq!(status["next_step"]["kind"], "gridlock", "{status:#}");
    assert_eq!(status["next_step"]["scenarios"], json!(["Without breakdowns"]));
    assert!(status["next"].as_str().unwrap().contains("Press A > Press B > Press A"), "{}", status["next"]);
}

#[test]
fn forgetting_a_run_forgets_its_findings() {
    let (_folder, user) = folder("findings-forget", false);
    let results = run(&user, 1);

    user.call("forget_run", json!({ "run": results["run"] })).unwrap();

    let sql = format!("SELECT count(*) FROM findings WHERE run = '{}'", results["run"].as_str().unwrap());
    let rows = user.call("query_results", json!({ "sql": sql })).unwrap();
    assert_eq!(rows["rows"][0][0], 0);
}
