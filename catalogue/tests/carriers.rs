//! An MU class's figures through the operations (ADR 0036, spec issue 235, PR 3b): a run of a
//! model that carries keeps each MU class's figures in the results store, and an expectation
//! naming an MU class is judged from them.

mod common;

use common::Setup;
use serde_json::{json, Value};

/// A loop of 3 pallets: the Assembly station loads 2 parts onto each, the Disassembly station sends
/// the parts to Shipping and the pallet back round through a Buffer.
fn carrier_loop(lines: Value) -> String {
    json!({
        "format_version": 4,
        "classes": [
            { "name": "Pallet", "parent": "MU", "attributes": { "capacity": { "x": 2 } } },
            { "name": "Part", "parent": "MU" }
        ],
        "instances": [
            { "name": "Pallets", "class": "Source", "attributes": { "mu_class": "Pallet", "limit": 3 } },
            { "name": "Parts", "class": "Source", "attributes": { "interval": "10", "mu_class": "Part" } },
            { "name": "Assembly", "class": "AssemblyStation", "attributes": { "process_time": "20", "main": { "class": "Pallet" }, "parts": [{ "entrance": 2, "count": 2 }] } },
            { "name": "Disassembly", "class": "DisassemblyStation", "attributes": { "process_time": "5", "unload": [{ "class": "Part", "exit": 1 }] } },
            { "name": "Shipping", "class": "Drain" },
            { "name": "Return", "class": "Buffer" }
        ],
        "connections": [
            { "from": "Pallets", "to": "Assembly", "exit": 1, "entrance": 1 },
            { "from": "Parts", "to": "Assembly", "exit": 1, "entrance": 2 },
            { "from": "Assembly", "to": "Disassembly", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Return", "exit": 2, "entrance": 1 },
            { "from": "Return", "to": "Assembly", "exit": 1, "entrance": 3 }
        ],
        "scenarios": [{ "name": "Without breakdowns", "length": "1h" }],
        "expectations": lines.as_array().unwrap().iter().map(|line| { let mut line = line.clone(); line["scenarios"] = json!(["Without breakdowns"]); line }).collect::<Vec<_>>()
    })
    .to_string()
}

#[test]
fn a_run_keeps_each_mu_classs_figures_and_judges_lines_about_them() {
    let setup = Setup::new("carriers-figures");
    let lines = json!([
        { "id": "three-pallets", "text": "Pallet.mus always <= 3" },
        { "id": "pallets-empty", "text": "Pallet.empty_share since start <= 50%" }
    ]);
    setup.ok("write_model", json!({ "path": "loop.json", "text": carrier_loop(lines) }));
    let started = setup.ok("start_run", json!({ "model": "loop.json", "scenario": "Without breakdowns" }));
    setup.catalogue.wait_for_runs();
    let run = started["run"].as_str().unwrap();

    // Every MU class, the built-in MU counting them all, as statistics of the class.
    let figures = setup.ok(
        "query_results",
        json!({ "sql": format!("SELECT object, statistic, value FROM statistics WHERE run = '{run}' AND built_in_class = 'MU' AND statistic IN ('mus', 'max_mus') ORDER BY object, statistic") }),
    );
    let rows = figures["rows"].as_array().unwrap();
    let value = |object: &str, statistic: &str| rows.iter().find(|row| row[0] == object && row[1] == statistic).and_then(|row| row[2].as_f64());
    assert_eq!((value("Pallet", "mus"), value("Pallet", "max_mus")), (Some(3.0), Some(3.0)), "{figures:#}");
    assert_eq!(value("MU", "mus"), Some(value("Pallet", "mus").unwrap() + value("Part", "mus").unwrap()), "{figures:#}");
    let empty = setup.ok("query_results", json!({ "sql": format!("SELECT object, value FROM statistics WHERE run = '{run}' AND statistic = 'empty_share' ORDER BY object") }));
    // Only classes with carriers have a share of them carrying nothing: the MU counts Pallets.
    let empty_rows = empty["rows"].as_array().unwrap();
    assert_eq!(empty_rows.iter().map(|row| row[0].as_str().unwrap()).collect::<Vec<_>>(), ["MU", "Pallet"], "{empty:#}");
    let share = empty_rows[1][1].as_f64().unwrap();
    assert!(share > 0.5 && share < 0.7, "{share}");

    // Three pallets never more: met; carrying nothing more than half the time: not met.
    let results = setup.ok("run_results", json!({ "run": run }));
    let verdicts: Vec<(&str, &str)> = results["expectations"].as_array().unwrap().iter().map(|line| (line["id"].as_str().unwrap(), line["verdict"].as_str().unwrap())).collect();
    assert_eq!(verdicts, [("three-pallets", "met"), ("pallets-empty", "not_met")], "{results:#}");
    assert_eq!(results["expectations"][1]["subject"], "Pallet");
}

#[test]
fn list_figures_gives_an_mu_classs_figures_with_the_scopes_it_reads_them_over() {
    let setup = Setup::new("carriers-list-figures");
    let listed = setup.ok("list_figures", json!({ "of": "MU class" }));
    let figures: Vec<(&str, Vec<&str>)> = listed["figures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|figure| (figure["name"].as_str().unwrap(), figure["scopes"].as_array().unwrap().iter().map(|scope| scope.as_str().unwrap()).collect()))
        .collect();
    assert_eq!(figures, [("mean_mus", vec!["since start"]), ("max_mus", vec!["since start"]), ("mus", vec!["now", "always"]), ("empty_share", vec!["since start"]), ("length", vec![]), ("width", vec![])]);
}

#[test]
fn an_instance_named_like_an_mu_class_keeps_its_own_figures() {
    // The Buffer in the loop is called Pallet too: its figures are its own, the class's apart.
    let setup = Setup::new("carriers-same-name");
    let text = carrier_loop(json!([])).replace("\"Return\"", "\"Pallet\"");
    setup.ok("write_model", json!({ "path": "loop.json", "text": text }));
    let started = setup.ok("start_run", json!({ "model": "loop.json", "scenario": "Without breakdowns" }));
    setup.catalogue.wait_for_runs();
    let run = started["run"].as_str().unwrap();
    let stored = setup.ok(
        "query_results",
        json!({ "sql": format!("SELECT built_in_class, value FROM statistics WHERE run = '{run}' AND object = 'Pallet' AND statistic = 'max_mus' ORDER BY built_in_class") }),
    );
    let rows = stored["rows"].as_array().unwrap();
    assert_eq!(rows.iter().map(|row| row[0].as_str().unwrap()).collect::<Vec<_>>(), ["Buffer", "MU"], "{stored:#}");
    let buffer = rows[0][1].as_f64().unwrap();
    assert_ne!(buffer, rows[1][1].as_f64().unwrap(), "the Buffer never holds all three pallets at once");
    let results = setup.ok("run_results", json!({ "run": run, "objects": ["Pallet"], "figures": "all" }));
    let max_mus = &results["objects"][0]["figures"]["max_mus"];
    assert_eq!(max_mus.as_f64(), Some(buffer), "{results:#}");
}

#[test]
fn renaming_an_mu_class_renames_the_lines_about_it() {
    let setup = Setup::new("carriers-rename");
    let lines = json!([
        { "id": "three-pallets", "text": "Pallet.mus always <= 3" },
        { "id": "onto-pallets", "text": "Assembly.entering_mu.class in Pallet, Part" },
        { "id": "no-pallets-on-pallets", "text": "Disassembly.entering_mu.load.Pallet = 0" }
    ]);
    setup.ok("write_model", json!({ "path": "loop.json", "text": carrier_loop(lines) }));
    setup.ok("edit_model", json!({ "path": "loop.json", "changes": [{ "change": "rename_class", "name": "Pallet", "to": "Big tray" }] }));
    let model = setup.ok("read_model", json!({ "path": "loop.json" }));
    let text: Value = serde_json::from_str(model["text"].as_str().unwrap()).unwrap();
    let lines: Vec<&str> = text["expectations"].as_array().unwrap().iter().map(|line| line["text"].as_str().unwrap()).collect();
    assert_eq!(lines, ["Big tray.mus always <= 3", "Assembly.entering_mu.class in Big tray, Part", "Disassembly.entering_mu.load.Big tray = 0"]);
}

#[test]
fn a_run_judges_lines_about_each_entering_mus_load() {
    let setup = Setup::new("carriers-entering-load");
    let lines = json!([
        { "id": "full", "text": "Disassembly.entering_mu.load.Part = 2" },
        { "id": "overfull", "text": "Disassembly.entering_mu.load >= 3" }
    ]);
    setup.ok("write_model", json!({ "path": "loop.json", "text": carrier_loop(lines) }));
    let started = setup.ok("start_run", json!({ "model": "loop.json", "scenario": "Without breakdowns" }));
    setup.catalogue.wait_for_runs();
    let results = setup.ok("run_results", json!({ "run": started["run"] }));
    let lines = results["expectations"].as_array().unwrap();
    assert_eq!((lines[0]["verdict"].as_str(), lines[0]["figure"].as_str()), (Some("met"), Some("load.Part")), "{results:#}");
    assert_eq!(lines[1]["verdict"], "not_met");
    assert_eq!(lines[1]["violation"]["class"], "Pallet", "{results:#}");
}
