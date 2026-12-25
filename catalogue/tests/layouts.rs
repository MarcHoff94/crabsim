//! Layouts through the catalogue (ADR 0046, spec issue 416, PR L2): reading them with the models
//! that stand in each, making and changing one with its DXF files, having a model stand in one,
//! and the operations every file has: claims, history, undo, adopting, copying and deleting.

mod common;

use common::{Setup, TempFolder};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

const HALL: &str = "layouts/hall 3.json";
/// The start of a DXF, which is all crabsim looks at when it takes one in.
const DXF: &str = "  0\nSECTION\n  2\nHEADER\n  0\nENDSEC\n  0\nEOF\n";
const LINE: &str = r#"{ "format_version": 5, "instances": [
    { "name": "In", "class": "Source", "attributes": { "interval": "60" } },
    { "name": "Out", "class": "Drain" }
], "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }] }"#;

/// The user on a folder with `line.json`, and two DXF files in `layouts/drawings/`.
fn place(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.folder.write("layouts/drawings/hall.dxf", DXF);
    setup.folder.write("layouts/drawings/machines.dxf", DXF);
    setup
}

fn agent_on(setup: &Setup) -> Catalogue {
    let mut settings = Settings::new(&setup.folder.path, Source::CliAgent);
    settings.agent = Some("claude-code".to_string());
    Catalogue::open(settings).unwrap()
}

fn claim(agent: &Catalogue, path: &str) {
    agent.call("claim_model", json!({ "path": path, "goal": "fit the hall", "doing": "the layout" })).unwrap();
}

fn drawings(setup: &Setup) -> Value {
    setup.ok("get_layouts", json!({ "path": HALL }))["layouts"][0]["drawings"].clone()
}

#[test]
fn a_layout_is_made_changed_and_read_with_the_models_that_stand_in_it() {
    let setup = place("layouts-made");
    assert_eq!(setup.ok("get_layouts", json!({})), json!({ "layouts": [], "files": ["hall.dxf", "machines.dxf"] }));

    let made = setup.ok(
        "set_layout",
        json!({ "path": HALL, "description": "Hall 3 as built", "drawings": [
            { "file": "hall.dxf", "unit": "cm", "scale": "1:100", "base_point": { "x": 345678.5, "y": 10 }, "position": { "x": -2.5, "y": 1 }, "rotation_degrees": 90, "strength": "40%", "layers_off": ["Dimensions"] },
            { "file": "machines.dxf" }
        ] }),
    );
    assert_eq!((made["created"].clone(), made.get("warnings")), (json!(true), None), "{made}");

    // What is left out stays, and `""` gives the DXF's own unit back.
    let changed = setup.ok("set_layout", json!({ "path": HALL, "expected_hash": made["file_hash"], "drawings": [{ "file": "HALL.dxf", "unit": "", "strength": "80%", "layers_off": [] }] }));
    assert!(changed.get("created").is_none(), "{changed}");
    let hall = json!({ "file": "hall.dxf", "scale": "1:100", "base_point": { "x": 345678.5, "y": 10.0 }, "position": { "x": -2.5, "y": 1.0 }, "rotation_degrees": 90.0, "strength": "80%" });
    assert_eq!(drawings(&setup), json!([hall, { "file": "machines.dxf" }]));
    assert_eq!(setup.err("set_layout", json!({ "path": HALL, "expected_hash": made["file_hash"], "description": "x" }))["kind"], "conflict");

    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 4, "y": 2.5 } }));
    setup.ok("copy_model", json!({ "from": "line.json", "to": "plant/variant.json" }));
    let read = setup.ok("get_layouts", json!({}));
    let layout = &read["layouts"][0];
    assert_eq!((&layout["name"], &layout["path"], &layout["file_hash"], &layout["description"]), (&json!("hall 3"), &json!(HALL), &changed["file_hash"], &json!("Hall 3 as built")));
    assert_eq!(layout["used_by"], json!(["line.json", "plant/variant.json"]));

    setup.ok("set_layout", json!({ "path": HALL, "description": "", "remove_drawings": ["hall.dxf"] }));
    assert_eq!(drawings(&setup), json!([{ "file": "machines.dxf" }]));
    assert!(setup.folder.join("layouts/drawings/hall.dxf").is_file(), "its DXF stays for other layouts");
    // It is saved in the layout's canonical form.
    assert_eq!(setup.folder.read(HALL), "{\n  \"layout_version\": 1,\n  \"drawings\": [\n    {\n      \"file\": \"machines.dxf\"\n    }\n  ]\n}\n");
}

#[test]
fn a_call_that_cant_all_apply_changes_nothing_and_says_why() {
    let setup = place("layouts-refused");
    setup.ok("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf" }] }));
    let before = setup.folder.read(HALL);
    for (input, kind, says) in [
        (json!({ "path": "line.json", "description": "x" }), "invalid_input", "isn't a layout's path"),
        (json!({ "path": "layouts/north/hall.json" }), "invalid_input", "isn't a layout's path"),
        (json!({ "path": "../layouts/hall.json" }), "outside_models_folder", "outside the models folder"),
        (json!({ "path": "layouts/HALL 3.json" }), "already_exists", "differing only in capitals"),
        (json!({ "path": HALL, "drawings": [{ "file": "halls.dxf" }] }), "not_found", "which holds `hall.dxf`, `machines.dxf`"),
        (json!({ "path": HALL, "drawings": [{ "file": "../hall.dxf" }] }), "invalid_input", "without its folder"),
        (json!({ "path": HALL, "drawings": [{ "file": "hall.dwg" }] }), "invalid_input", "is no DXF file"),
        (json!({ "path": HALL, "remove_drawings": ["machines.dxf"] }), "not_found", "it shows `hall.dxf`"),
        (json!({ "path": HALL, "description": "new", "drawings": [{ "file": "hall.dxf", "scale": "1:0" }] }), "invalid_model", "problem"),
        (json!({ "path": HALL, "drawings": [{ "file": "hall.dxf", "unit": "miles" }] }), "invalid_model", "problem"),
        (json!({ "path": HALL, "drawings": [{ "file": "hall.dxf", "strength": "140%" }] }), "invalid_model", "problem"),
    ] {
        let error = setup.err("set_layout", input.clone());
        assert!(error["kind"] == kind && error["message"].as_str().unwrap().contains(says), "{input}: {error}");
        assert_eq!(setup.folder.read(HALL), before, "{input}");
    }
    let missing = setup.err("use_layout", json!({ "path": "line.json", "layout": "hall" }));
    assert!(missing["message"].as_str().unwrap().contains("there is no layout `hall`: there are `hall 3`"), "{missing}");
    assert_eq!(setup.err("get_layouts", json!({ "path": "layouts/hall 4.json" }))["kind"], "not_found");
}

/// The user gives a DXF from anywhere, an agent one from its drafts folder.
#[test]
fn a_dxf_is_copied_in_and_replaced_only_when_asked() {
    let setup = place("layouts-from");
    let outside = TempFolder::new("layouts-customer");
    outside.write("site.dxf", DXF);
    outside.write("site v2.dxf", &format!("999\nsecond\n{DXF}"));
    outside.write("site.dwg", "AC1032 binary");
    outside.write("plan.dxf", "%PDF-1.7");
    let from = |file: &str| outside.join(file).display().to_string();
    let set = |file: &str, replace: bool| json!({ "path": HALL, "drawings": [{ "file": "site.dxf", "from": from(file), "replace": replace }] });

    setup.ok("set_layout", set("site.dxf", false));
    assert_eq!(setup.folder.read("layouts/drawings/site.dxf"), DXF);
    // The same file again is no other file.
    setup.ok("set_layout", set("site.dxf", false));
    let refused = setup.err("set_layout", set("site v2.dxf", false));
    assert!(refused["kind"] == "already_exists" && refused["message"].as_str().unwrap().contains("replace: true"), "{refused}");
    assert_eq!(setup.folder.read("layouts/drawings/site.dxf"), DXF);
    setup.ok("set_layout", set("site v2.dxf", true));
    assert!(setup.folder.read("layouts/drawings/site.dxf").contains("second"));
    for (file, says) in [("site.dwg", "save it as DXF"), ("plan.dxf", "isn't a DXF file"), ("none.dxf", "there is no file")] {
        let refused = setup.err("set_layout", set(file, true));
        assert!(refused["message"].as_str().unwrap().contains(says), "{refused}");
    }
    assert!(outside.join("site.dxf").is_file(), "the user's own file is copied, never moved");

    let agent = agent_on(&setup);
    claim(&agent, HALL);
    let refused = agent.call("set_layout", set("site.dxf", true)).unwrap_err();
    assert!(refused.message.contains("outside your drafts folder"), "{refused}");
    setup.folder.write(".crabsim/drafts/claude-code/walls.dxf", DXF);
    agent.call("set_layout", json!({ "path": HALL, "drawings": [{ "file": "walls.dxf", "from": "walls.dxf" }] })).unwrap();
    assert!(!setup.folder.join(".crabsim/drafts/claude-code/walls.dxf").exists(), "a draft goes once it is used");
    // Nothing half copied stays, whatever was refused.
    let mut left: Vec<String> = std::fs::read_dir(setup.folder.join("layouts/drawings")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["hall.dxf", "machines.dxf", "site.dxf", "walls.dxf"]);
}

#[test]
fn a_layout_has_one_editor_at_a_time_and_a_history() {
    let setup = place("layouts-claims");
    let agent = agent_on(&setup);
    let refused = agent.call("set_layout", json!({ "path": HALL })).unwrap_err();
    assert!(refused.message.contains("claim `layouts/hall 3.json` with claim_model"), "{refused}");
    claim(&agent, HALL);
    agent.call("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf" }] })).unwrap();
    let made = setup.folder.read(HALL);
    agent.call("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf", "strength": "40%", "position": { "x": 1, "y": 2 } }], "remove_drawings": [] })).unwrap();
    let refused = setup.err("set_layout", json!({ "path": HALL, "description": "mine" }));
    assert_eq!(refused["kind"], "not_editor", "the user takes it first, as a model: {refused}");

    let history = agent.call("get_history", json!({ "path": HALL })).unwrap();
    assert_eq!(history["entries"].as_array().unwrap().len(), 1, "{history}");
    assert_eq!(history["entries"][0]["what"], "set the drawing hall.dxf position=1,2 strength=40%");
    assert_eq!(history["entries"][0]["author"], "agent-1 (claude-code)");
    agent.call("undo_model", json!({ "path": HALL })).unwrap();
    assert_eq!(setup.folder.read(HALL), made);
    agent.call("redo_model", json!({ "path": HALL })).unwrap();
    assert_ne!(setup.folder.read(HALL), made);

    // Taken by the user, it is the user's until released, and the agent then reads it again.
    setup.ok("take_model", json!({ "path": HALL }));
    setup.ok("set_layout", json!({ "path": HALL, "description": "mine" }));
    setup.ok("release_model", json!({ "path": HALL }));
    let stale = agent.call("set_layout", json!({ "path": HALL, "description": "the agent's" })).unwrap_err();
    assert_eq!(stale.to_json()["kind"], "model_changed");
    setup.ok("take_model", json!({ "path": HALL }));
    setup.ok("set_layout", json!({ "path": HALL, "description": "mine again" }));
    setup.ok("release_model", json!({ "path": HALL }));
    agent.call("get_layouts", json!({})).unwrap();
    agent.call("set_layout", json!({ "path": HALL, "description": "the agent's" })).unwrap();
    assert_eq!(agent.call("release_model", json!({ "path": HALL })).unwrap(), json!({ "released": true }));
}

#[test]
fn a_layout_is_copied_deleted_and_adopted_as_a_model_is() {
    let setup = place("layouts-files");
    setup.ok("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf" }] }));
    setup.ok("copy_model", json!({ "from": HALL, "to": "layouts/hall 4.json" }));
    assert_eq!(setup.folder.read("layouts/hall 4.json"), setup.folder.read(HALL));
    let refused = setup.err("copy_model", json!({ "from": HALL, "to": "hall 5.json" }));
    assert!(refused["message"].as_str().unwrap().contains("isn't a layout's path"), "{refused}");
    // A layout isn't a model to the operations on models, nor listed as one.
    assert_eq!(setup.ok("list_models", json!({}))["models"], json!(["line.json"]));
    for (operation, input) in [
        ("add_instances", json!({ "path": HALL, "instances": [{ "name": "A", "class": "Station" }] })),
        ("run_commands", json!({ "path": HALL, "commands": "add Station as A" })),
        ("write_model", json!({ "path": HALL, "text": LINE, "overwrite": true })),
        ("write_model", json!({ "path": "layouts/new.json", "text": "{ \"layout_version\": 1 }" })),
    ] {
        let refused = setup.err(operation, input);
        assert!(refused["message"].as_str().unwrap().contains("set_layout"), "{operation}: {refused}");
    }

    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 3" }));
    let refused = setup.err("delete_model", json!({ "path": HALL }));
    assert!(refused["message"].as_str().unwrap().contains("`line.json` stands in this layout"), "{refused}");
    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 4" }));
    setup.ok("delete_model", json!({ "path": HALL }));
    assert!(!setup.folder.join(HALL).exists());

    // Written by hand: read, validated, and changed only once adopted.
    setup.folder.write("layouts/hall 4.json", "{ \"layout_version\": 1, \"drawings\": [{ \"file\": \"gone.dxf\" }] }");
    let by_hand = &setup.ok("get_layouts", json!({}))["layouts"][0];
    assert_eq!(by_hand["changed_outside"], true, "{by_hand}");
    assert_eq!(by_hand["warnings"][0]["pointer"], "/drawings/0/file", "{by_hand}");
    assert_eq!(setup.err("set_layout", json!({ "path": "layouts/hall 4.json", "description": "x" }))["kind"], "changed_outside");
    assert_eq!(setup.ok("adopt_model", json!({ "path": "layouts/hall 4.json" }))["problems"], json!([]));
    setup.ok("set_layout", json!({ "path": "layouts/hall 4.json", "description": "x" }));

    setup.folder.write("layouts/hall 4.json", "{ \"layout_version\": 1, \"drawings\": [{ \"file\": \"hall.dxf\", \"strength\": \"140%\" }] }");
    let read = &setup.ok("get_layouts", json!({}))["layouts"][0];
    assert_eq!(read["problems"][0]["pointer"], "/drawings/0/strength", "{read}");
    let validated = setup.ok("validate_model", json!({ "path": "layouts/hall 4.json" }));
    assert_eq!((&validated["valid"], &validated["problems"][0]["pointer"]), (&json!(false), &json!("/drawings/0/strength")), "{validated}");
    assert_eq!(setup.ok("adopt_model", json!({ "path": "layouts/hall 4.json" }))["problems"].as_array().unwrap().len(), 1);
}

#[test]
fn a_model_stands_in_a_layout_where_it_is_put_and_a_missing_one_is_a_warning() {
    let setup = place("layouts-used");
    for name in ["hall 3", "hall 4"] {
        setup.ok("set_layout", json!({ "path": format!("layouts/{name}.json") }));
    }
    let layout = || serde_json::from_str::<Value>(&setup.folder.read("line.json")).unwrap().get("layout").cloned();
    let answer = setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 4, "y": 2.5 }, "rotation_degrees": 90 }));
    assert_eq!(answer["valid"], true, "{answer}");
    // Moved alone, it keeps its turn; another layout starts at the model's zero.
    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 5, "y": 2.5 } }));
    assert_eq!(layout(), Some(json!({ "name": "hall 3", "position": { "x": 5.0, "y": 2.5 }, "rotation_degrees": 90.0 })));
    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 4" }));
    assert_eq!(layout(), Some(json!({ "name": "hall 4" })));
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" }))["warnings"], json!([]));
    std::fs::remove_file(setup.folder.join("layouts/hall 4.json")).unwrap();
    let warnings = setup.ok("validate_model", json!({ "path": "line.json" }))["warnings"].clone();
    assert_eq!((&warnings[0]["pointer"], warnings.as_array().unwrap().len()), (&json!("/layout/name"), 1), "{warnings}");
    let said: Vec<Value> = setup.ok("get_history", json!({ "path": "line.json" }))["entries"].as_array().unwrap().iter().map(|entry| entry["what"].clone()).collect();
    assert_eq!(said, ["stand in the layout hall 4", "stand in the layout hall 3 at 5 2.5", "stand in the layout hall 3 at 4 2.5 turned 90°"]);
    setup.ok("use_layout", json!({ "path": "line.json", "layout": "" }));
    assert_eq!(layout(), None);
    assert_eq!(setup.err("use_layout", json!({ "path": "line.json", "layout": "", "rotation_degrees": 3 }))["kind"], "invalid_input");
}

/// A run never reads a layout, so standing in another one leaves a check as current as it was.
#[test]
fn a_check_stays_current_when_the_model_stands_in_another_layout() {
    let setup = place("layouts-checked");
    setup.ok("set_layout", json!({ "path": HALL }));
    setup.ok("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "Out.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"] }] }));
    setup.ok("run_scenarios", json!({ "path": "line.json", "names": ["Without breakdowns"] }));
    setup.catalogue.wait_for_runs();
    let current = || {
        let status = setup.ok("get_status", json!({ "path": "line.json" }));
        status["scenarios"].as_array().unwrap().iter().find(|scenario| scenario["name"] == "Without breakdowns").unwrap()["current"].clone()
    };
    assert_eq!(current(), true);
    setup.ok("use_layout", json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 4, "y": 0 } }));
    assert_eq!(current(), true);
    // Nor the note of a table's CSV file (ADR 0044).
    setup.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Pauses", "class": "List", "attributes": { "value_type": "Time", "rows": ["30s"] } }] }));
    setup.ok("run_scenarios", json!({ "path": "line.json", "names": ["Without breakdowns"] }));
    setup.catalogue.wait_for_runs();
    assert_eq!(current(), true);
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Pauses", "attribute": "csv_file", "value": "pauses.csv" }] }));
    assert_eq!(current(), true);
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "In", "attribute": "interval", "value": "30" }] }));
    assert_eq!(current(), false);
}

/// What the operations that touch large files cost, for a front-end that must not wait for them:
/// `cargo test -p crabsim-catalogue --test layouts -- --ignored --nocapture what_layouts_cost`.
#[test]
#[ignore = "a measurement"]
fn what_layouts_cost_beside_large_models_and_drawings() {
    let setup = place("layouts-cost");
    let instances: Vec<Value> = (0..6_000).map(|n| json!({ "name": format!("Station {n}"), "class": "Station", "position": { "x": n, "y": 0 }, "attributes": { "process_time": "00:00:50", "description": "one of many Stations, to make the file as large as a real one" } })).collect();
    let text = serde_json::to_string_pretty(&json!({ "format_version": 5, "layout": { "name": "hall 3" }, "instances": instances })).unwrap();
    setup.ok("set_layout", json!({ "path": HALL }));
    for n in 0..10 {
        setup.folder.write(&format!("large {n}.json"), &text);
    }
    let outside = TempFolder::new("layouts-cost-dxf");
    outside.write("site.dxf", &format!("{DXF}{}", "  0\nLINE\n 10\n123456.789\n 20\n123456.789\n".repeat(1_250_000)));
    let timed = |what: &str, operation: &str, input: Value| {
        let start = std::time::Instant::now();
        setup.ok(operation, input);
        println!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
    };
    println!("ten models of {:.1} MB and a DXF of {:.0} MB", text.len() as f64 / 1e6, std::fs::metadata(outside.join("site.dxf")).unwrap().len() as f64 / 1e6);
    timed("get_layouts", "get_layouts", json!({}));
    timed("set_layout, moving a drawing", "set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf", "position": { "x": 1, "y": 0 } }] }));
    timed("set_layout, copying the DXF in", "set_layout", json!({ "path": HALL, "drawings": [{ "file": "site.dxf", "from": outside.join("site.dxf").display().to_string() }] }));
}

/// A model of `count` Stations in a row 4 m apart, in `hall 3`.
fn row_of_stations(count: usize) -> String {
    let stations: Vec<Value> = (0..count).map(|at| json!({ "name": format!("S{at}"), "class": "Station", "position": { "x": 4 * at, "y": 0 } })).collect();
    json!({ "format_version": 5, "layout": { "name": "hall 3" }, "instances": stations, "connections": [] }).to_string()
}

fn hall() -> Value {
    json!({
        "outline": [[-5, -10], [45, -10], [45, 10], [-5, 10]],
        "wall_height": 8,
        "pillars": [{ "size": [0.6, 0.6], "at": [8, 0] }, { "size": ["500 mm", 0.5], "every": [12, 12], "from": [2, -6], "to": [26, 6] }],
        "keep_clear": [{ "name": "Aisle", "area": [[-5, 4], [45, 4], [45, 5], [-5, 5]] }],
        "clearance": 0.5
    })
}

#[test]
fn a_hall_is_set_part_by_part_and_read_as_it_is_set() {
    let setup = place("layouts-hall");
    let read = || setup.ok("get_layouts", json!({ "path": HALL }))["layouts"][0].clone();
    setup.ok("set_layout", json!({ "path": HALL, "hall": hall() }));
    let first = read();
    assert_eq!(first["hall"]["outline"], json!([[-5.0, -10.0], [45.0, -10.0], [45.0, 10.0], [-5.0, 10.0]]));
    assert_eq!((&first["hall"]["pillars"][1]["size"], &first["hall"]["clearance"], &first["drawings"]), (&json!([0.5, 0.5]), &json!(0.5), &json!([])));

    // What get_layouts gives is what set_layout takes, and what is left out stays.
    let changed = setup.ok("set_layout", json!({ "path": HALL, "hall": first["hall"] }));
    assert_eq!(changed["file_hash"], first["file_hash"]);
    setup.ok("set_layout", json!({ "path": HALL, "hall": { "pillars": [], "clearance": 0, "wall_height": "7 m", "outline": [[-5, -10], [45, -10], [45, 12], [-5, 12]] } }));
    let second = read();
    assert_eq!((second["hall"].get("pillars"), second["hall"].get("clearance"), &second["hall"]["wall_height"]), (None, None, &json!(7.0)));
    assert_eq!((&second["hall"]["outline"], &second["hall"]["keep_clear"]), (&json!([[-5.0, -10.0], [45.0, -10.0], [45.0, 12.0], [-5.0, 12.0]]), &first["hall"]["keep_clear"]));
    setup.ok("set_layout", json!({ "path": HALL, "hall": { "outline": [], "keep_clear": [], "wall_height": 0 } }));
    assert_eq!(read().get("hall"), None);

    // The change history words each part, and undo brings it back.
    let history = setup.ok("get_history", json!({ "path": HALL })).to_string();
    for says in ["set the hall's outline to -5,-10 45,-10 45,12 -5,12", "remove the hall's pillars", "remove the hall's areas kept clear", "set the hall's wall height to 7 m"] {
        assert!(history.contains(says), "{says}: {history}");
    }
    setup.ok("undo_model", json!({ "path": HALL }));
    assert_eq!(read()["hall"], second["hall"]);
}

#[test]
fn a_pillar_without_a_size_is_refused_saying_to_ask_for_it() {
    let setup = place("layouts-pillar-size");
    let refused = setup.err("set_layout", json!({ "path": HALL, "hall": { "pillars": [{ "at": [8, 0] }], "walls": 3 } }));
    assert_eq!(refused["kind"], "invalid_model");
    let problems = refused["problems"].as_array().unwrap();
    let pillar = problems.iter().find(|problem| problem["pointer"] == "/hall/pillars/0").unwrap_or_else(|| panic!("{refused}"));
    assert!(pillar["message"].as_str().unwrap().contains("Ask for it, or write in the layout's `description` what is assumed"), "{refused}");
    assert!(problems.iter().any(|problem| problem["pointer"] == "/hall/walls"), "a part there is no such as is a problem: {refused}");
    assert!(refused["message"].as_str().unwrap().contains("`kind` `hall`"), "{refused}");
    assert!(!setup.folder.join(HALL).exists());
}

#[test]
fn describe_model_gives_the_floor_a_model_takes_and_how_many_objects_are_out_of_place() {
    let setup = place("layouts-floor");
    assert_eq!(setup.ok("describe_model", json!({ "path": "line.json" })).get("floor"), None, "nothing has a position and there is no layout");
    setup.ok("write_model", json!({ "path": "row.json", "text": row_of_stations(6) }));
    // Its layout isn't there yet, which is a warning of validate_model.
    let floor = setup.ok("describe_model", json!({ "path": "row.json" }))["floor"].clone();
    assert_eq!((&floor["layout"], floor.get("out_of_place"), &floor["floor_length_m"]), (&json!("hall 3"), None, &json!(22.0)), "{floor}");
    setup.ok("set_layout", json!({ "path": HALL, "hall": hall() }));
    let floor = setup.ok("describe_model", json!({ "path": "row.json" }))["floor"].clone();
    assert_eq!((&floor["out_of_place"], &floor["overlaps"], &floor["collisions"], floor.get("without_position")), (&json!(1), &json!(0), &json!(0), None), "{floor}");
    let area = floor["floor_length_m"].as_f64().unwrap() * floor["floor_width_m"].as_f64().unwrap();
    assert!((floor["floor_space_m2"].as_f64().unwrap() - area).abs() < 0.02, "{floor}");
}

#[test]
fn a_hall_in_the_wrong_place_is_told_once_rather_than_for_every_object() {
    let setup = place("layouts-folded");
    setup.ok("write_model", json!({ "path": "row.json", "text": row_of_stations(40) }));
    setup.ok("set_layout", json!({ "path": HALL, "hall": { "outline": [[300, 0], [340, 0], [340, 20], [300, 20]], "pillars": [{ "size": [0.6, 0.6], "at": [8, 0] }] } }));
    let about_hall = |catalogue: &Catalogue| {
        let warnings = catalogue.call("validate_model", json!({ "path": "row.json" })).unwrap()["warnings"].clone();
        warnings.as_array().unwrap().iter().filter(|warning| warning["message"].as_str().unwrap().contains("hall 3")).cloned().collect::<Vec<_>>()
    };
    let told = about_hall(&setup.catalogue);
    assert_eq!(told.len(), 7, "the pillar's, the five worst of the walls and one for the rest: {told:?}");
    let rest = told.iter().find(|warning| warning["count"] == 35).unwrap_or_else(|| panic!("{told:?}"));
    assert!(rest["message"].as_str().unwrap().contains("35 more objects don't fit with the walls of `hall 3`. So many are rarely all misplaced"), "{rest}");
    assert_eq!(rest["names"].as_array().unwrap().len(), 5);
    // The worst are those furthest out, which here are the first.
    assert!(told.iter().any(|warning| warning["name"] == "S0" && warning.get("count").is_none()), "{told:?}");

    // The window marks each object, so it gets every warning.
    let folder = setup.folder.path.clone();
    drop(setup.catalogue);
    let window = Catalogue::open(Settings::new(&folder, Source::Ui)).unwrap();
    assert_eq!(about_hall(&window).len(), 41);
}
