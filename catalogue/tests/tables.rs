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
fn a_csv_file_is_read_and_written_only_when_asked() {
    let setup = milling("tables-csv");
    let write = |more: Value| {
        let mut asked = json!({ "path": "line.json", "table": "Cycle times", "file": "data/times.csv" });
        asked.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        asked
    };
    let model = setup.folder.read("line.json");
    assert_eq!(setup.ok("write_rows", write(json!({ "separator": ";" }))), json!({ "file": "data/times.csv", "count": 1 }));
    assert_eq!(setup.folder.read_beside("data/times.csv"), "\u{feff}Part;Mill\r\nFrame;00:00:45\r\n");
    assert_eq!(setup.folder.read("line.json"), model, "writing a file changes no model");
    let refused = setup.err("write_rows", write(json!({})));
    assert!(refused["message"].as_str().unwrap().contains("is there already"), "{refused}");

    // Changed outside, it changes nothing here until it is read.
    setup.folder.write_beside("data/times.csv", "Mill;Part\n47,5;Frame\n");
    assert_eq!(rows(&setup, json!({ "table": "Cycle times" }))["rows"], json!([["Frame", "00:00:45"]]));
    setup.ok("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": "data/times.csv", "replace": true }));
    let read = rows(&setup, json!({ "table": "Cycle times" }));
    assert_eq!((&read["rows"], &read["csv_file"]), (&json!([["Frame", "00:00:47.500"]]), &json!("data/times.csv")));
    assert!(setup.folder.join("data/times.csv").is_file(), "a file beside the crabsim file stays");
    // The note goes with the rows.
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "restore Cycle times.rows" }));
    assert_eq!(rows(&setup, json!({ "table": "Cycle times" })).get("csv_file"), None);
    setup.ok("undo_model", json!({ "path": "line.json" }));
    setup.ok("undo_model", json!({ "path": "line.json" }));
    let back = rows(&setup, json!({ "table": "Cycle times" }));
    assert_eq!((&back["rows"], back.get("csv_file")), (&json!([["Frame", "00:00:45"]]), None), "one step");

    // The separator there stays.
    setup.ok("write_rows", write(json!({ "overwrite": true })));
    assert_eq!(setup.folder.read_beside("data/times.csv"), "\u{feff}Part;Mill\r\nFrame;00:00:45\r\n");
    let run = setup.start(json!({ "model": "line.json", "length": "1h", "observations": 1 }));
    setup.finished(&run);
    setup.ok("write_rows", json!({ "run": run, "table": "Pauses", "file": "pauses.csv" }));
    assert_eq!(setup.folder.read_beside("pauses.csv"), "\u{feff}00:00:30\r\n");

    setup.folder.write_beside("bad.csv", "Part,Mill\nFrame,soon\n");
    let refused = setup.err("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": "bad.csv" }));
    assert!(refused["message"].as_str().unwrap().contains("`bad.csv`, line 2, column `Mill`"), "{refused}");
    for outside in ["../times.csv", ".crabsim/times.csv", "line.json"] {
        setup.err("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": outside }));
        setup.err("write_rows", json!({ "path": "line.json", "table": "Cycle times", "file": outside, "overwrite": true }));
    }
    // Rows added to those there aren't what the file held, so it isn't noted.
    setup.folder.write_beside("more.csv", "Part,Mill\nMU,5s\n");
    setup.ok("add_rows", json!({ "path": "line.json", "table": "Cycle times", "file": "more.csv" }));
    let more = rows(&setup, json!({ "table": "Cycle times" }));
    assert_eq!((&more["count"], more.get("csv_file")), (&json!(2), None));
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

/// Rows too many to give are counted without being written first, a table's own and those of an
/// attribute of the user's own alike, and from the same number on.
#[test]
fn from_a_thousand_rows_on_only_their_number_is_given() {
    let setup = milling("tables-counted");
    let columns = json!([{ "name": "No", "type": "Int" }]);
    let own = json!({ "own_attributes": { "times": { "type": "Table", "columns": columns } } });
    setup.ok("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Press", "parent": "Station", "attributes": own }] }));
    for count in [1000, 1001] {
        let rows: Vec<Value> = (0..count).map(|n| json!([n % 10])).collect();
        let (name, press) = (format!("Table {count}"), format!("Press {count}"));
        let table = json!({ "columns": columns, "row_index": "none", "rows": rows });
        setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": name, "class": "Table", "attributes": table }, { "name": press, "class": "Press" }] }));
        // Its rows are found by the first column unless it says otherwise.
        let own: Vec<Value> = (0..count).map(|n| json!([n])).collect();
        setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": press, "attribute": "times", "value": own }] }));
        let shown = |object: &str, list: &str, attribute: &str| {
            let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": object }, "all": true }));
            got[list].as_array().unwrap().iter().find(|value| value["attribute"] == attribute).unwrap().clone()
        };
        for value in [shown(&name, "attributes", "rows"), shown(&press, "own", "times")] {
            assert_eq!((value.get("value"), &value["count"], &value["from"]), (None, &json!(count), &json!("instance")));
        }
    }
}

/// Orders with a status and a time due, one of them without.
fn dated(name: &str) -> Setup {
    let setup = milling(name);
    let columns = json!([{ "name": "Order", "type": "Int" }, { "name": "Status", "type": "String" }, { "name": "Due", "type": "Time" }]);
    let rows = json!([[1, "open", "9h"], [2, "done", "7h"], [3, "open", "7h"], [4, "open", null], [5, "open", "6h"]]);
    setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Jobs", "class": "Table", "attributes": { "columns": columns, "rows": rows } }] }));
    setup
}

#[test]
fn get_rows_gives_the_rows_a_condition_holds_for() {
    let setup = dated("tables-where");
    let found = rows(&setup, json!({ "table": "Jobs", "where": "Status = open and Due < 8:00:00" }));
    assert_eq!((&found["count"], &found["matching"], &found["places"]), (&json!(5), &json!(2), &json!([3, 5])));
    assert_eq!(found["rows"], json!([[3, "open", "07:00:00"], [5, "open", "06:00:00"]]));
    assert_eq!(found.get("next"), None);
    // `from` and `next` are places in the table, whichever rows match.
    let page = rows(&setup, json!({ "table": "Jobs", "where": "Status = open", "limit": 2 }));
    assert_eq!((&page["matching"], &page["places"], &page["next"]), (&json!(4), &json!([1, 3]), &json!(4)));
    let rest = rows(&setup, json!({ "table": "Jobs", "where": "Status = open", "limit": 2, "from": 4 }));
    assert_eq!((&rest["matching"], &rest["places"], rest.get("next")), (&json!(4), &json!([4, 5]), None));
    let none = rows(&setup, json!({ "table": "Jobs", "where": "Order > 5" }));
    assert_eq!((&none["matching"], &none["rows"], none.get("places")), (&json!(0), &json!([]), None));
    assert_eq!(rows(&setup, json!({ "table": "Pauses", "where": ">= 30s" }))["places"], json!([1]));
    for (input, says) in [
        (json!({ "where": "State = open" }), "no column `State`: it has"),
        (json!({ "where": "Due < soon" }), "column `Due`"),
        (json!({ "where": "Due" }), "Status = open and Due < 8:00:00"),
        (json!({ "where": "Due is empty", "rows": ["#1"] }), "not both"),
    ] {
        let mut input = input;
        (input["path"], input["table"]) = (json!("line.json"), json!("Jobs"));
        let refused = setup.err("get_rows", input);
        assert!(refused["kind"] == "invalid_input" && refused["message"].as_str().unwrap().contains(says), "{refused}");
    }
}

#[test]
fn sort_rows_puts_them_in_order_as_one_step() {
    let setup = dated("tables-sort");
    let sort = |by: Value| setup.ok("sort_rows", json!({ "path": "line.json", "table": "Jobs", "by": by }));
    let order = || rows(&setup, json!({ "table": "Jobs" }))["rows"].as_array().unwrap().iter().map(|row| row[0].as_i64().unwrap()).collect::<Vec<_>>();
    assert_eq!(sort(json!(["Due"]))["valid"], true);
    assert_eq!(order(), [5, 2, 3, 1, 4], "rows alike stay in order, empty cells come last");
    sort(json!(["Status", "#3 descending"]));
    assert_eq!(order(), [2, 1, 3, 5, 4]);
    let history = setup.ok("get_history", json!({ "path": "line.json" }));
    assert_eq!((&history["entries"][0]["what"], &history["entries"][1]["what"]), (&json!("sort Jobs by Status, #3 descending"), &json!("sort Jobs by Due")));
    setup.ok("undo_model", json!({ "path": "line.json" }));
    assert_eq!(order(), [5, 2, 3, 1, 4]);

    setup.ok("add_rows", json!({ "path": "line.json", "table": "Pauses", "rows": ["10s", "50s"] }));
    for (by, sorted) in [(json!([]), json!(["00:00:10", "00:00:30", "00:00:50"])), (json!(["descending"]), json!(["00:00:50", "00:00:30", "00:00:10"]))] {
        setup.ok("sort_rows", json!({ "path": "line.json", "table": "Pauses", "by": by }));
        assert_eq!(rows(&setup, json!({ "table": "Pauses" }))["rows"], sorted);
    }

    let before = setup.folder.read("line.json");
    for (table, by, says) in [("Jobs", json!([]), "name the columns"), ("Jobs", json!(["Du"]), "no column `Du`: it has"), ("Jobs", json!(["Due", "#3"]), "twice"), ("Pauses", json!(["Due"]), "descending")] {
        let refused = setup.err("sort_rows", json!({ "path": "line.json", "table": table, "by": by }));
        assert!(refused["message"].as_str().unwrap().contains(says), "{refused}");
    }
    assert_eq!(setup.folder.read("line.json"), before);
}
