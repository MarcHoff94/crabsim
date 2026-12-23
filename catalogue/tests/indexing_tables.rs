//! Indexing tables through the catalogue (ADR 0034, spec issue 256, PR 2): `get_attributes`, what
//! a run stores, the likely bottleneck and expectations about one.

mod common;

use common::Setup;
use serde_json::json;

/// A Source of an MU a second, a table of four places, the second working 10 s and the third 5 s,
/// indexing in 2 s, and a Drain.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"1"}},
  {"name":"Rotor","class":"IndexingTable","attributes":{"places":[{"process_time":"0"},{"process_time":"10"},{"process_time":"5"},{"process_time":"0"}],"index_time":"2"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Rotor","exit":1,"entrance":1},
  {"from":"Rotor","to":"Out","exit":1,"entrance":1}]}"#;

fn setup(name: &str) -> Setup {
    let setup = Setup::with_threads(name, 2);
    setup.ok("write_model", json!({ "path": "rotor.json", "text": crabsim_model::load(LINE).unwrap().save() }));
    setup
}

#[test]
fn get_attributes_gives_an_indexing_tables_dwell_time_and_cycle() {
    let setup = setup("table_attributes");
    // `all`, since get_attributes leaves out what is set nowhere by default (spec issue 258, PR 3).
    let rotor = setup.ok("get_attributes", json!({ "path": "rotor.json", "target": { "instance": "Rotor" }, "all": true }));
    assert_eq!(rotor["built_in_class"], "IndexingTable");
    assert_eq!(rotor["table"], json!({ "dwell_time": "00:00:10", "cycle_time": "00:00:12" }));
    let names: Vec<&str> = rotor["attributes"].as_array().unwrap().iter().map(|a| a["attribute"].as_str().unwrap()).collect();
    for name in ["places", "load_place", "unload_place", "index_time", "failures", "distribution", "detour"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(!names.contains(&"capacity") && !names.contains(&"process_time"));
    let source = setup.ok("get_attributes", json!({ "path": "rotor.json", "target": { "instance": "In" } }));
    assert!(source.get("table").is_none());
}

#[test]
fn a_tables_run_is_stored_as_a_stations_and_it_can_be_the_bottleneck() {
    let setup = setup("table_run");
    let run = setup.start(json!({ "model": "rotor.json", "length": "1:00:00", "observations": 1 }));
    setup.finished(&run);
    let rotor = setup.stored(&run, "Rotor");
    // A full table passes on an MU every 12 s: about 300 in the hour.
    let out = setup.stored(&run, "Out");
    assert!((out[&1]["mus_in"] - 299.0).abs() <= 1.0, "{out:?}");
    assert!(rotor[&1]["working_share"] > 0.95, "{rotor:?}");
    // Its cycles, each from one indexing's end to the next's.
    assert_eq!(rotor[&1]["mean_cycle_time_s"], 12.0, "{rotor:?}");
    assert_eq!(rotor[&1]["mean_dwell_time_s"], 10.0, "{rotor:?}");
    let found = setup.ok("find_bottleneck", json!({ "run": run }));
    assert_eq!(found["likely"]["instance"], "Rotor", "{found}");
}

#[test]
fn an_expectation_can_be_about_every_indexing_table() {
    let setup = setup("table_expectation");
    setup.ok(
        "edit_model",
        json!({ "path": "rotor.json", "changes": [
            { "change": "add_expectation", "id": "busy", "text": "every IndexingTable.working_share since start >= 90%" },
            { "change": "add_expectation", "id": "cycle", "text": "Rotor.mean_cycle_time_s since start <= 12s" },
            { "change": "add_expectation", "id": "dwell", "text": "Rotor.mean_dwell_time_s last 10min >= 10s" },
            { "change": "add_expectation", "id": "quick", "text": "Rotor.mean_cycle_time_s since start <= 11s" }
        ] }),
    );
    let checked = setup.ok("run_scenarios", json!({ "path": "rotor.json", "names": ["Without breakdowns"], "wait": 60, "full": true }));
    let verdict = |id: &str| checked["status"]["expectations"].as_array().unwrap().iter().find(|line| line["id"] == id).map(|line| line["verdict"].clone()).unwrap_or_else(|| panic!("{id} in {checked}"));
    for id in ["busy", "cycle", "dwell"] {
        assert_eq!(verdict(id), "met", "{id}: {checked}");
    }
    assert_eq!(verdict("quick"), "not_met", "{checked}");
    // Only a table has them, though it reports as a Station.
    let refused = setup.err("edit_model", json!({ "path": "rotor.json", "changes": [{ "change": "add_expectation", "text": "every Station.mean_cycle_time_s since start <= 12s" }] }));
    assert!(refused.to_string().contains("a Station has no `mean_cycle_time_s`"), "{refused}");
}
