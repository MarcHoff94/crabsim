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

/// `milling` with the Cycle times' rows in the CSV file `times.csv` and one scenario to check.
fn milling_from_csv(name: &str, time: &str) -> Setup {
    let setup = milling(name);
    setup.folder.write("times.csv", &format!("Part,Mill\nFrame,{time}\n"));
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Cycle times", "attribute": "rows", "value": { "file": "times.csv" } }] }));
    setup
}

#[test]
fn a_check_and_the_models_hash_go_by_what_its_csv_files_hold() {
    let setup = milling_from_csv("tables-csv-check", "45s");
    setup.ok("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "Out.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"] }] }));
    let current = |status: &Value| status["scenarios"][0]["current"] == true;
    let checked = setup.ok("run_scenarios", json!({ "path": "line.json", "wait": 60 }));
    assert!(current(&checked["status"]), "{checked:#}");
    let hash = setup.ok("read_model", json!({ "path": "line.json" }))["model_hash"].clone();
    let status = || setup.ok("get_status", json!({ "path": "line.json" }));
    assert!(current(&status()));

    setup.folder.write("times.csv", "Part,Mill\nFrame,50s\n");
    assert!(!current(&status()), "the file holds another time");
    assert_ne!(setup.ok("read_model", json!({ "path": "line.json" }))["model_hash"], hash);
    let again = setup.ok("run_scenarios", json!({ "path": "line.json", "wait": 60 }));
    assert_eq!(again["started"], json!(["Without breakdowns", "With breakdowns"]));
    assert!(current(&again["status"]));

    // A file that makes the model wrong shows at once, though the model file didn't change.
    setup.folder.write("times.csv", "Part,Mill\nFrame,often\n");
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" }))["valid"], false);
    setup.folder.write("times.csv", "Part,Mill\nFrame,45s\n");
    assert_eq!(setup.ok("read_model", json!({ "path": "line.json" }))["model_hash"], hash, "what it held at first gives the hash of then");
}

#[test]
fn a_run_keeps_the_csv_files_it_ran_with_until_it_is_forgotten() {
    let setup = milling_from_csv("tables-csv-runs", "45s");
    let run = setup.start(json!({ "model": "line.json", "length": "1h", "observations": 1 }));
    setup.finished(&run);
    let same = setup.start(json!({ "model": "line.json", "length": "1h", "observations": 1, "label": "same" }));
    setup.finished(&same);
    let kept = |of: &str| setup.ok("query_results", json!({ "sql": format!("SELECT count(*) FROM {of}") }))["rows"][0][0].clone();
    assert_eq!((kept("run_table_files"), kept("table_files")), (json!(2), json!(1)), "two runs of the same file keep it once");
    let model = |run: &str| setup.ok("query_model", json!({ "run": run, "query": { "kind": "find_instances", "class": "Table" } }));
    let before = model(&run);

    std::fs::remove_file(setup.folder.join("times.csv")).unwrap();
    assert_eq!(model(&run), before);
    let decisions = setup.ok("get_decisions", json!({ "run": run, "object": "In", "limit": 2 }));
    assert!(decisions.get("model_changed").is_none(), "{decisions:#}");
    setup.err("start_run", json!({ "model": "line.json", "length": "1h" }));

    setup.ok("forget_run", json!({ "run": run }));
    assert_eq!((kept("run_table_files"), kept("table_files")), (json!(1), json!(1)));
    setup.ok("forget_run", json!({ "run": same }));
    assert_eq!((kept("run_table_files"), kept("table_files")), (json!(0), json!(0)));
}

fn rows(setup: &Setup, input: Value) -> Value {
    let mut asked = json!({ "path": "line.json" });
    asked.as_object_mut().unwrap().extend(input.as_object().unwrap().clone());
    setup.ok("get_rows", asked)
}

#[test]
fn rows_are_read_a_page_at_a_time_or_by_entry() {
    let setup = milling("tables-rows");
    let read = rows(&setup, json!({ "table": "Cycle times" }));
    let columns = json!([{ "heading": "Part", "headed_by": "name", "type": "Class<MU>" }, { "heading": "Mill", "headed_by": "object", "type": "Time" }]);
    assert_eq!((&read["columns"], &read["row_index"], &read["count"], &read["from"]), (&columns, &json!("Part"), &json!(1), &json!("instance")));
    assert_eq!(read["rows"], json!([["Frame", "00:00:45"]]));
    let list = rows(&setup, json!({ "table": "Pauses" }));
    assert_eq!((&list["value_type"], &list["rows"], list.get("columns")), (&json!("Time"), &json!(["00:00:30"]), None));

    let many: Vec<String> = (1..=120).map(|n| format!("{n}s")).collect();
    setup.ok("add_rows", json!({ "path": "line.json", "table": "Pauses", "rows": many, "replace": true }));
    let page = rows(&setup, json!({ "table": "Pauses" }));
    assert_eq!((page["count"].clone(), page["rows"].as_array().unwrap().len(), page["next"].clone()), (json!(120), 50, json!(51)));
    let last = rows(&setup, json!({ "table": "Pauses", "from": 119, "limit": 10 }));
    assert_eq!((last["rows"].clone(), last.get("next")), (json!(["00:01:59", "00:02:00"]), None));
    assert_eq!(rows(&setup, json!({ "table": "Pauses", "from": 500 }))["rows"], json!([]));
    let chosen = rows(&setup, json!({ "table": "Pauses", "rows": ["#7", "#2"] }));
    assert_eq!((&chosen["rows"], &chosen["places"]), (&json!(["00:00:07", "00:00:02"]), &json!([7, 2])));
    for (input, says) in [
        (json!({ "table": "Cycle time" }), "Cycle times"),
        (json!({ "table": "Mill" }), "Mill"),
        (json!({ "table": "Cycle times", "rows": ["Door"] }), "no row has `Door` in the row index `Part`"),
    ] {
        let mut input = input;
        input["path"] = json!("line.json");
        let refused = setup.err("get_rows", input);
        assert!(refused["message"].as_str().unwrap().contains(says), "{refused}");
    }
}

#[test]
fn cells_and_rows_are_changed_by_entry_and_place_as_the_table_stood() {
    let setup = milling("tables-change-rows");
    let change = |name: &str, input: Value| {
        let mut asked = json!({ "path": "line.json", "table": "Cycle times" });
        asked.as_object_mut().unwrap().extend(input.as_object().unwrap().clone());
        setup.ok(name, asked)
    };
    setup.ok("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Door", "parent": "MU" }, { "name": "Lid", "parent": "MU" }] }));
    let added = change("add_rows", json!({ "rows": [["Door", "30s"], { "Mill": "20s", "Part": "Lid" }] }));
    assert_eq!((&added["changed"], &added["valid"]), (&json!(2), &json!(true)));
    let table = || rows(&setup, json!({ "table": "Cycle times" }))["rows"].clone();
    assert_eq!(table(), json!([["Frame", "00:00:45"], ["Door", "00:00:30"], ["Lid", "00:00:20"]]));

    // Both cells are found before either is set, though the first gives the second's row a new entry.
    change("set_cells", json!({ "cells": [{ "column": "Part", "row": "Door", "value": "Lid" }, { "column": "Mill", "row": "Lid", "value": "25s" }, { "column": "#1", "row": "#3", "value": "Door" }] }));
    assert_eq!(table(), json!([["Frame", "00:00:45"], ["Lid", "00:00:30"], ["Door", "00:00:25"]]));
    change("remove_rows", json!({ "rows": ["Lid", "#3"] }));
    change("add_rows", json!({ "rows": [["Lid", null]], "before": "Frame" }));
    assert_eq!(table(), json!([["Lid", null], ["Frame", "00:00:45"]]));
    let history = setup.ok("get_history", json!({ "path": "line.json" }));
    let said: Vec<&str> = history["entries"].as_array().unwrap().iter().take(4).map(|entry| entry["what"].as_str().unwrap()).collect();
    assert_eq!(said, ["add 1 row to Cycle times", "remove from Cycle times the rows Lid, #3", "set Cycle times[Part, Door] Lid, [Mill, Lid] 25s, [#1, #3] Door", "add 2 rows to Cycle times"]);

    let before = setup.folder.read("line.json");
    for (name, input, says) in [
        ("set_cells", json!({ "cells": [{ "column": "Mill", "row": "Door", "value": "5s" }] }), "[Mill, Door]: no row has `Door`"),
        ("set_cells", json!({ "cells": [{ "column": "Mil", "row": "Lid", "value": "5s" }] }), "did you mean `Mill`"),
        ("set_cells", json!({ "cells": [{ "column": "Mill", "row": "Lid", "value": true }] }), "of the wrong type"),
        ("add_rows", json!({ "rows": [["Door"]] }), "of the wrong type"),
        ("remove_rows", json!({ "rows": ["Lid", "#1"] }), "twice"),
    ] {
        let mut asked = json!({ "path": "line.json", "table": "Cycle times" });
        asked.as_object_mut().unwrap().extend(input.as_object().unwrap().clone());
        let refused = setup.err(name, asked);
        assert!(refused["message"].as_str().unwrap().contains(says), "{name} {input}: {refused}");
    }
    assert_eq!(setup.folder.read("line.json"), before);

    // Two rows of one entry are a mistake to mend, not a wrong type.
    let twice = change("add_rows", json!({ "rows": [["Lid", "5s"]] }));
    assert_eq!((&twice["valid"], &twice["problems"]), (&json!(false), &json!(1)));
}

#[test]
fn a_table_inherited_in_a_cell_or_of_ones_own_is_changed_where_it_is() {
    let setup = milling("tables-places");
    let ok = |name: &str, input: Value| {
        let mut asked = json!({ "path": "line.json" });
        asked.as_object_mut().unwrap().extend(input.as_object().unwrap().clone());
        setup.ok(name, asked)
    };
    // A class's rows, which an instance gets a copy of with its first change.
    let columns = json!([{ "name": "Part", "type": "Class<MU>" }, { "name": "Steps", "type": "Table", "columns": [{ "name": "What", "type": "String" }, { "name": "Takes", "type": "Time" }] }]);
    ok("add_classes", json!({ "classes": [{ "name": "Plan", "parent": "Table", "attributes": { "columns": columns, "rows": [["Frame", null]] } }] }));
    ok("add_instances", json!({ "instances": [{ "name": "Plan 1", "class": "Plan" }, { "name": "Plan 2", "class": "Plan" }] }));
    assert_eq!(rows(&setup, json!({ "table": "Plan 1" }))["class"], "Plan");
    ok("add_rows", json!({ "table": "Plan 1[Steps, Frame]", "rows": [["clean", "10s"], ["dry", "20s"]] }));
    ok("set_cells", json!({ "table": "Plan 1[Steps, Frame]", "cells": [{ "column": "Takes", "row": "dry", "value": "25s" }] }));
    assert_eq!(rows(&setup, json!({ "table": "Plan 1" }))["rows"], json!([["Frame", [["clean", "00:00:10"], ["dry", "00:00:25"]]]]));
    assert_eq!((rows(&setup, json!({ "table": "Plan 2" }))["rows"].clone(), rows(&setup, json!({ "table": "Plan" }))["rows"].clone()), (json!([["Frame", null]]), json!([["Frame", null]])));
    let steps: Vec<Value> = (0..9).map(|n| json!([format!("step {n}"), "1s"])).collect();
    ok("add_rows", json!({ "table": "Plan[Steps, Frame]", "rows": steps }));
    assert_eq!(rows(&setup, json!({ "table": "Plan 2" }))["rows"], json!([["Frame", { "count": 9 }]]), "a longer table in a cell is counted");

    // An attribute of the user's own.
    ok("add_classes", json!({ "classes": [{ "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "pauses": { "type": "List<Time>", "default": ["30s"] } } } }] }));
    ok("add_instances", json!({ "instances": [{ "name": "Press 1", "class": "Press" }] }));
    ok("add_rows", json!({ "table": "Press 1.pauses", "rows": ["40s"] }));
    ok("run_commands", json!({ "commands": "set Press 1.pauses[#1] 35s; set plan 1[Steps, Frame][Takes, clean] 5" }));
    assert_eq!(rows(&setup, json!({ "table": "Press 1.pauses" }))["rows"], json!(["00:00:35", "00:00:40"]));
    assert_eq!(rows(&setup, json!({ "table": "Plan 1[Steps, Frame]", "rows": ["clean"] }))["rows"], json!([["clean", "00:00:05"]]));
}

#[test]
fn new_columns_keep_the_cells_under_their_headings() {
    let setup = milling("tables-columns");
    setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Saw", "class": "Station" }] }));
    let set = |columns: Value| setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Cycle times", "attribute": "columns", "value": columns }] }));
    let table = || rows(&setup, json!({ "table": "Cycle times" }))["rows"].clone();
    let (part, mill, saw) = (json!({ "name": "Part", "type": "Class<MU>" }), json!({ "object": "Mill", "type": "Time" }), json!({ "object": "Saw", "type": "Time" }));
    set(json!([part, saw, mill]));
    assert_eq!(table(), json!([["Frame", null, "00:00:45"]]), "a column added between");
    set(json!([{ "name": "Product", "type": "Class<MU>" }, mill]));
    assert_eq!(table(), json!([["Frame", "00:00:45"]]), "one gone and one renamed");
    // Rows given with their columns are for those.
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [
        { "name": "Cycle times", "attribute": "rows", "value": [["50s", "Frame"]] },
        { "name": "Cycle times", "attribute": "columns", "value": [mill, part] },
        { "name": "Cycle times", "attribute": "row_index", "value": "Part" }
    ] }));
    assert_eq!(table(), json!([["00:00:50", "Frame"]]));
}

#[test]
fn a_csv_files_rows_are_taken_into_the_model_and_never_written() {
    let setup = milling_from_csv("tables-csv-import", "45s");
    let refused = setup.err("set_cells", json!({ "path": "line.json", "table": "Cycle times", "cells": [{ "column": "Mill", "row": "Frame", "value": "50s" }] }));
    assert!(refused["message"].as_str().unwrap().contains("its rows lie in `times.csv`") && refused["message"].as_str().unwrap().contains("add_rows"), "{refused}");
    assert_eq!(rows(&setup, json!({ "table": "Cycle times" }))["file"], "times.csv");
    let renamed = setup.ok("rename_class", json!({ "path": "line.json", "name": "Frame", "to": "Frame A" }));
    assert_eq!((&renamed["not_renamed"][0]["text"], &renamed["valid"]), (&json!("`times.csv` still names `Frame`: crabsim doesn't write CSV files"), &json!(false)));
    setup.folder.write("times.csv", "Mill;Part\n47,5;Frame A\n");
    setup.ok("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": "times.csv", "replace": true }));
    let read = rows(&setup, json!({ "table": "Cycle times" }));
    assert_eq!((&read["rows"], read.get("file")), (&json!([["Frame A", "00:00:47.500"]]), None));
    assert!(setup.folder.join("times.csv").exists(), "a file of the models folder stays");
    setup.folder.write("bad.csv", "Part,Mill\nFrame A,soon\n");
    let refused = setup.err("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": "bad.csv" }));
    assert!(refused["message"].as_str().unwrap().contains("`bad.csv`, line 2, column `Mill`"), "{refused}");
    for outside in ["../times.csv", ".crabsim/times.csv", "gone.csv"] {
        setup.err("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": outside }));
    }
}

#[test]
fn commands_and_sweeps_set_cells_and_a_process_time_reads_one() {
    let setup = milling("tables-commands");
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Mill.process_time 30s; set Mill.process_time Cycle times[this, mu.class]; set cycle[Mill, Frame] 50s" }));
    assert_eq!(saved(&setup)["instances"][1]["attributes"]["process_time"], json!({ "table": "Cycle times[this, mu.class]", "default": "00:00:20" }));
    assert_eq!(rows(&setup, json!({ "table": "Cycle times" }))["rows"], json!([["Frame", "00:00:50"]]));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Mill.process_time Cycle times[this, mu.class] | default 15s" }));
    assert_eq!(saved(&setup)["instances"][1]["attributes"]["process_time"]["default"], "00:00:15");
    for (command, says) in [("set Cycle times[Mill, Frame]", "set it to what?"), ("restore Cycle times[Mill, Frame]", "all together"), ("set Nothing[Mill, Frame] 5s", "no instance"), ("connect Mill > Pauses", "`Pauses` is a table")] {
        let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": command }));
        assert!(refused["message"].as_str().unwrap().contains(says), "{command}: {refused}");
    }
    let swept = setup.ok("start_run", json!({ "model": "line.json", "length": "8h", "observations": 1, "sweep": ["Cycle times[Mill, Frame] 40s, 90s"], "wait": 60 }));
    let of = |run: usize| {
        let run = swept["variants"][run]["run"].clone();
        setup.ok("get_rows", json!({ "run": run, "table": "Cycle times" }))["rows"].clone()
    };
    assert_eq!((of(0), of(1)), (json!([["Frame", "00:00:40"]]), json!([["Frame", "00:01:30"]])), "{swept}");
}

#[test]
fn a_long_table_is_counted_where_an_objects_values_are_shown() {
    let setup = milling("tables-long");
    let many: Vec<Value> = (0..5000).map(|n| json!([format!("order {n}"), n])).collect();
    let columns = json!([{ "name": "Order", "type": "String" }, { "name": "Count", "type": "Int" }]);
    setup.ok("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Orders", "parent": "Table", "attributes": { "columns": columns, "rows": many } }] }));
    setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Orders 1", "class": "Orders", "attributes": { "rows": many } }] }));
    let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": "Orders 1" }, "all": true }));
    let shown = got["attributes"].as_array().unwrap().iter().find(|value| value["attribute"] == "rows").unwrap();
    assert_eq!((shown.get("value"), &shown["count"], &shown["from"]), (None, &json!(5000), &json!("instance")));
    for (name, input) in [
        ("get_attributes", json!({ "target": { "class": "Orders" } })),
        ("query_model", json!({ "query": { "kind": "class_tree" } })),
        ("query_model", json!({ "query": { "kind": "find_instances", "class": "Table" } })),
        ("describe_model", json!({})),
        ("get_status", json!({ "full": true })),
        ("get_history", json!({})),
        ("validate_model", json!({})),
        ("get_rows", json!({ "table": "Orders 1" })),
    ] {
        let mut input = input;
        input["path"] = json!("line.json");
        let size = setup.ok(name, input.clone()).to_string().len();
        assert!(size < 9_000, "{name} {input} answers {size} bytes");
    }
}
