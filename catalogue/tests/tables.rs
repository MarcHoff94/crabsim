//! Tables and lists (ADR 0044, spec issue 403) through the operations: a model file with them is
//! changed, renamed in and run as any other, and they are left out where every other object has
//! figures or passes MUs on.

mod common;

use common::Setup;
use serde_json::{json, Value};

/// In -> Mill -> Out, the Mill's time in a table beside it, and a list.
fn milling(name: &str) -> Setup {
    let setup = Setup::new(name);
    let text = json!({
        "format_version": 5,
        "classes": [{ "name": "Frame", "parent": "MU" }, { "name": "Times", "parent": "Table" }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60", "mu_class": "Frame" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": { "table": "Cycle times[this, mu.class]", "default": "20" } } },
            { "name": "Out", "class": "Drain" },
            { "name": "Cycle times", "class": "Times", "attributes": { "columns": [{ "name": "Part", "type": "Class<MU>" }, { "object": "Mill", "type": "Time" }], "rows": [["Frame", "45s"]] } },
            { "name": "Pauses", "class": "List", "attributes": { "value_type": "Time", "rows": ["30s"] } }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    setup.ok("write_model", json!({ "path": "line.json", "text": text.to_string() }));
    setup
}

fn saved(setup: &Setup) -> Value {
    serde_json::from_str(&setup.folder.read("line.json")).unwrap()
}

#[test]
fn a_table_has_no_figures_and_no_place_in_the_flow() {
    let setup = milling("tables-figures");
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" }))["warnings"], json!([]));
    let described = setup.ok("describe_model", json!({ "path": "line.json" }));
    assert_eq!((&described["unreachable"]["count"], &described["dead_ends"]["count"]), (&json!(0), &json!(0)));
    let run = setup.start(json!({ "model": "line.json", "length": "8h", "observations": 2 }));
    setup.finished(&run);
    let objects = setup.ok("query_results", json!({ "sql": format!("SELECT DISTINCT object FROM statistics WHERE run = '{run}' ORDER BY object") }));
    assert_eq!(objects["rows"], json!([["In"], ["Mill"], ["Out"]]));
    let results = setup.ok("run_results", json!({ "run": run, "figures": "all" }));
    let shown: Vec<&str> = results["objects"].as_array().unwrap().iter().map(|object| object["name"].as_str().unwrap()).collect();
    assert_eq!(shown, ["In", "Mill", "Out"]);
    assert_eq!(setup.err("run_results", json!({ "run": run, "objects": ["Pauses"] }))["message"], "`Pauses` is a table, which has no figures");
    assert_eq!(setup.err("run_results", json!({ "run": run, "classes": ["Times"] }))["message"], "`Times` is a class of tables, which have no figures");
    let other = setup.start(json!({ "model": "line.json", "length": "8h", "observations": 2, "label": "again" }));
    setup.finished(&other);
    assert_eq!(setup.err("compare_runs", json!({ "a": run, "b": other, "objects": ["Pauses"] }))["message"], "`Pauses` is a table, which has no figures");
    assert_eq!(setup.err("compare_runs", json!({ "a": run, "b": other, "classes": ["Times"] }))["message"], "`Times` is a class of tables, which have no figures");
}

#[test]
fn a_table_is_added_changed_and_renamed_in_as_any_object() {
    let setup = milling("tables-changes");
    setup.ok("rename_instance", json!({ "path": "line.json", "name": "Mill", "to": "Mill 1" }));
    setup.ok("rename_class", json!({ "path": "line.json", "name": "Frame", "to": "Parts/Frame" }));
    setup.ok("rename_instance", json!({ "path": "line.json", "name": "Cycle times", "to": "Times" }));
    let file = saved(&setup);
    assert_eq!(file["instances"][1]["attributes"]["process_time"]["table"], "Times[this, mu.class]");
    assert_eq!(file["instances"][3]["attributes"]["columns"][1]["object"], "Mill 1");
    assert_eq!(file["instances"][3]["attributes"]["rows"], json!([["Parts/Frame", "00:00:45"]]));
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Times", "attribute": "rows", "value": [["Parts/Frame", "50s"]] }] }));
    assert_eq!(saved(&setup)["instances"][3]["attributes"]["rows"], json!([["Parts/Frame", "00:00:50"]]));
    setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "More", "class": "List" }] }));
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" }))["valid"], true);
}
