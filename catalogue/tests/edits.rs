//! The change operations agents change a model with (ADR 0041, spec issue 353, PR E4): one an
//! action, taking a list where an action can be done many times; a model saved with the problems a
//! change leaves, which its answer counts, so a model is built over several calls; a list's items
//! that can't apply named, nothing written; `null` restoring what a class gives; the same change
//! giving the same file; `copy_of` a library's class naming what it also added; and the expectations'
//! operations an agent has only when the user gives them.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Audience, Catalogue, ErrorKind, Settings, Source};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

/// A models folder with `line.json`, the user's catalogue on it and an agent's that claimed it.
struct Place {
    folder: TempFolder,
    agent: Catalogue,
}

impl Place {
    fn new(name: &str) -> Place {
        let folder = TempFolder::new(name);
        Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.call("claim_model", json!({ "path": "line.json", "goal": "a buffered line", "doing": "adding a buffer" })).unwrap();
        Place { folder, agent }
    }

    /// The agent's call, which must go through, its answer fitting its schema.
    fn ok(&self, name: &str, input: Value) -> Value {
        let output = self.agent.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input}: {error}"));
        assert_fits_its_schema(&self.agent, name, &output);
        output
    }

    fn saved(&self) -> Value {
        serde_json::from_str(&self.folder.read("line.json")).unwrap()
    }

    fn hash(&self) -> String {
        Sha256::digest(self.folder.read("line.json").as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn problems(&self) -> usize {
        self.ok("validate_model", json!({ "path": "line.json" }))["problems"].as_array().unwrap().len()
    }
}

#[test]
fn each_change_operation_answers_the_files_hash_and_the_problems_it_leaves() {
    let place = Place::new("edits-every");
    let given: Vec<String> = ["add_expectations", "set_expectation", "remove_expectations", "add_scenario", "set_scenario", "remove_scenario"].map(String::from).to_vec();
    place.agent.give_operations(&given);
    place.folder.write("layouts/hall 3.json", "{ \"layout_version\": 1 }");
    let path = json!("line.json");
    // In order, each with whether it leaves the model valid: a Buffer's capacity of 0 is a
    // problem, saved as it is, and 4 mends it.
    let table: Vec<(&str, Value, bool)> = vec![
        ("add_instances", json!({ "path": path, "instances": [{ "name": "Spare", "class": "Station", "position": { "x": 3, "y": 3 } }] }), true),
        ("move_instances", json!({ "path": path, "moves": [{ "name": "Spare", "position": { "x": 4, "y": 3 } }] }), true),
        ("rename_instance", json!({ "path": path, "name": "Spare", "to": "Spare 2" }), true),
        ("change_class", json!({ "path": path, "instances": [{ "name": "Spare 2", "class": "Buffer" }] }), true),
        ("set_instance_values", json!({ "path": path, "values": [{ "name": "Spare 2", "attribute": "capacity", "value": 0 }] }), false),
        ("set_instance_values", json!({ "path": path, "values": [{ "name": "Spare 2", "attribute": "capacity", "value": 4 }] }), true),
        ("connect", json!({ "path": path, "connections": [{ "from": "In", "to": "Spare 2" }, { "from": "Spare 2", "to": "Out" }] }), true),
        ("set_connection", json!({ "path": path, "from": "Spare 2", "to": "Out", "description": "spare" }), true),
        ("disconnect", json!({ "path": path, "connections": [{ "from": "In", "to": "Spare 2" }, { "from": "Spare 2", "to": "Out" }] }), true),
        ("remove_instances", json!({ "path": path, "names": ["Spare 2"] }), true),
        ("set_model_description", json!({ "path": path, "description": "A line" }), true),
        ("use_layout", json!({ "path": path, "layout": "hall 3", "position": { "x": 4, "y": 2.5 } }), true),
        ("add_folder", json!({ "path": path, "folder": "Cells" }), true),
        ("add_classes", json!({ "path": path, "classes": [{ "name": "Cells/Lathe", "parent": "Cells/Mill" }, { "name": "Cells/Mill", "parent": "Station" }] }), true),
        ("set_class_values", json!({ "path": path, "values": [{ "name": "Cells/Mill", "attribute": "process_time", "value": "10" }] }), true),
        ("set_parent", json!({ "path": path, "classes": [{ "name": "Cells/Lathe", "parent": "Station" }] }), true),
        ("rename_class", json!({ "path": path, "name": "Cells/Lathe", "to": "Cells/Big lathe" }), true),
        ("move_to_folder", json!({ "path": path, "names": ["Cells/Big lathe"], "folder": "" }), true),
        ("remove_classes", json!({ "path": path, "names": ["Cells", "Big lathe"], "delete_dependents": true }), true),
        ("add_scenario", json!({ "path": path, "name": "Slow" }), true),
        ("set_scenario", json!({ "path": path, "name": "Slow", "length": "2d" }), true),
        ("remove_scenario", json!({ "path": path, "name": "Slow" }), true),
        ("add_expectations", json!({ "path": path, "expectations": [{ "id": "e1", "text": "Out.throughput_per_hour since start >= 1/h/h", "scenarios": ["Without breakdowns"] }] }), true),
        ("set_expectation", json!({ "path": path, "id": "e1", "text": "Out.throughput_per_hour since start >= 2/h" }), true),
        ("remove_expectations", json!({ "path": path, "ids": ["e1"] }), true),
        ("set_enums", json!({ "path": path, "enums": [{ "name": "Colour", "words": ["red", "blue"] }] }), true),
        ("rename_enum", json!({ "path": path, "name": "Colour", "word": "red", "to": "crimson" }), true),
        ("add_instances", json!({ "path": path, "instances": [{ "name": "Times", "class": "Table", "attributes": { "columns": [{ "name": "Part", "type": "String" }, { "name": "Time", "type": "Time" }] } }] }), true),
        ("add_rows", json!({ "path": path, "table": "Times", "rows": [["Frame", "45s"], ["Lid", "20s"]] }), true),
        ("set_cells", json!({ "path": path, "table": "Times", "cells": [{ "column": "Time", "row": "#2", "value": "25s" }] }), true),
        ("sort_rows", json!({ "path": path, "table": "Times", "by": ["Time"] }), true),
        ("remove_rows", json!({ "path": path, "table": "Times", "rows": ["#1"] }), true),
        ("add_request", json!({ "path": path, "reason": "a faster line", "drafts": [{ "id": "d1", "text": "Out.throughput_per_hour since start >= 1/h/h", "scenarios": ["Without breakdowns"] }] }), true),
        ("revise_request", json!({ "path": path, "id": "r1", "reason": "a faster line, soon" }), true),
        ("add_draft", json!({ "path": path, "request": "r1", "draft": { "id": "d2", "text": "Out.throughput_per_hour since start >= 2/h", "scenarios": ["Without breakdowns"] } }), true),
        ("set_draft", json!({ "path": path, "request": "r1", "id": "d2", "draft": { "text": "Out.throughput_per_hour since start >= 3/h" } }), true),
        ("remove_draft", json!({ "path": path, "request": "r1", "id": "d2" }), true),
        ("withdraw_request", json!({ "path": path, "id": "r1" }), true),
    ];
    // Every change operation an agent may be given is here.
    let mut offered: Vec<&str> = crabsim_catalogue::change_operations().into_iter().filter(|name| *name != "set_stream").collect();
    offered.sort_unstable();
    let mut tabled: Vec<&str> = table.iter().map(|(name, ..)| *name).collect();
    tabled.sort_unstable();
    tabled.dedup();
    assert_eq!(tabled, offered);

    let mut hash = place.hash();
    for (name, mut input, valid) in table {
        input["expected_hash"] = json!(hash);
        let answer = place.ok(name, input.clone());
        hash = place.hash();
        assert_eq!(answer["file_hash"], json!(hash), "{name}: the hash of the file it saved");
        assert!(answer["changed"].as_u64().unwrap() >= 1, "{name}: {answer}");
        assert_eq!((answer["valid"].as_bool().unwrap(), answer["problems"].as_u64().unwrap() as usize), (valid, place.problems()), "{name}: {answer}");
    }
}

#[test]
fn an_agent_is_never_offered_the_users_operations() {
    let place = Place::new("edits-offered");
    // What a front-end offers an agent: none of the user's, and of a profile's only those given.
    let offered: Vec<&str> = place.agent.operations().filter(|operation| !operation.user_only && operation.audience != Audience::Profile).map(|operation| operation.name).collect();
    for name in ["set_stream", "add_expectations", "set_expectation", "remove_expectations"] {
        assert!(!offered.contains(&name), "{name}");
    }
    assert!(offered.contains(&"add_instances") && offered.contains(&"run_commands"));
    assert!(place.agent.operations().all(|operation| operation.name != "edit_model"), "edit_model is gone (spec issue 353, E8)");
    let refused = place.agent.call("set_stream", json!({ "path": "line.json", "name": "In", "stream": 3 })).unwrap_err();
    assert!(refused.message.contains("only for the user"), "{refused}");
}

#[test]
fn items_that_cant_apply_are_named_and_nothing_is_written() {
    let place = Place::new("edits-named");
    let before = place.folder.read("line.json");
    let refused = place
        .agent
        .call(
            "add_instances",
            json!({ "path": "line.json", "instances": [
                { "name": "Store", "class": "Buffer", "position": { "x": 2, "y": 2 } },
                { "name": "Work", "class": "Station", "position": { "x": 2, "y": 4 } },
                { "name": "Twin", "copy_of": "Nothing", "position": { "x": 2, "y": 6 } }] }),
        )
        .unwrap_err();
    let message = refused.to_string();
    assert!(message.contains("instances/1 (Work)") && message.contains("instances/2 (Twin)"), "{message}");
    assert!(!message.contains("instances/0"), "{message}");
    assert_eq!(place.folder.read("line.json"), before, "nothing written");

    // An item giving neither a class nor what it copies is refused before anything is tried.
    let refused = place.agent.call("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Lost", "position": { "x": 1, "y": 1 } }] })).unwrap_err();
    assert!(refused.to_string().contains("instances/0 (Lost): give `class` or `copy_of`"), "{refused}");
    assert_eq!(place.folder.read("line.json"), before, "nothing written");
}

#[test]
fn a_buffer_goes_in_over_three_calls_the_model_saved_with_problems_between() {
    let place = Place::new("edits-three");
    let cut = place.ok("disconnect", json!({ "path": "line.json", "connections": [{ "from": "In", "to": "Work" }] }));
    assert_eq!(cut["changed"], 1);
    let added = place.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Store", "class": "Buffer", "position": { "x": 1.5, "y": 0 }, "attributes": { "capacity": 5 } }] }));
    // Each saved what it left, as validate_model counts it.
    assert_eq!(added["problems"].as_u64().unwrap() as usize, place.problems());
    let joined = place.ok("connect", json!({ "path": "line.json", "connections": [{ "from": "In", "to": "Store" }, { "from": "Store", "to": "Work" }] }));
    assert_eq!((&joined["valid"], &joined["problems"], &joined["changed"]), (&json!(true), &json!(0), &json!(2)));
    let saved = place.saved();
    let mut connections: Vec<(&str, &str)> = saved["connections"].as_array().unwrap().iter().map(|connection| (connection["from"].as_str().unwrap(), connection["to"].as_str().unwrap())).collect();
    connections.sort_unstable();
    assert_eq!(connections, [("In", "Store"), ("Store", "Work"), ("Work", "Out")]);
    assert_eq!(saved["instances"][3]["attributes"]["capacity"], 5);
}

#[test]
fn null_gives_back_what_the_class_gives_and_a_missing_value_is_refused() {
    let place = Place::new("edits-null");
    place.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "process_time", "value": null }] }));
    assert!(place.saved()["instances"][1].get("attributes").is_none(), "{}", place.saved());
    let attributes = place.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": "Work" } }));
    assert!(attributes.to_string().contains("process_time"), "{attributes}");

    let before = place.folder.read("line.json");
    let refused = place.agent.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "process_time" }] })).unwrap_err();
    assert!(refused.to_string().contains("value"), "{refused}");
    assert_eq!(place.folder.read("line.json"), before);
}

#[test]
fn the_same_change_gives_the_same_file() {
    let (one, two) = (Place::new("edits-same-1"), Place::new("edits-same-2"));
    let change = json!({ "path": "line.json", "instances": [{ "name": "Store", "class": "Buffer", "position": { "x": 1.5, "y": 2 }, "attributes": { "capacity": 3 } }] });
    let (first, second) = (one.ok("add_instances", change.clone()), two.ok("add_instances", change));
    assert_eq!(first["file_hash"], second["file_hash"]);
    assert_eq!(one.folder.read("line.json"), two.folder.read("line.json"));
    // Given again, it changes nothing: the name is taken.
    assert!(one.agent.call("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Store", "class": "Buffer", "position": { "x": 1.5, "y": 2 } }] })).is_err());
    assert_eq!(one.hash(), first["file_hash"].as_str().unwrap());
}

#[test]
fn a_stale_expected_hash_is_refused_and_nothing_written() {
    let place = Place::new("edits-stale");
    let hash = place.hash();
    place.ok("set_model_description", json!({ "path": "line.json", "description": "first", "expected_hash": hash }));
    let before = place.folder.read("line.json");
    let refused = place.agent.call("set_model_description", json!({ "path": "line.json", "description": "second", "expected_hash": hash })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Conflict, "{refused}");
    assert_eq!(place.folder.read("line.json"), before);
}

#[test]
fn classes_are_added_with_their_parent_in_the_same_call_and_moved_into_folders() {
    let place = Place::new("edits-classes");
    let added = place.ok(
        "add_classes",
        json!({ "path": "line.json", "classes": [
            { "name": "Cells/Fast mill", "parent": "Cells/Mill", "attributes": { "process_time": "3" } },
            { "name": "Cells/Mill", "parent": "Station" },
            { "name": "Twin mill", "copy_of": "Cells/Fast mill" }] }),
    );
    assert_eq!(added["changed"], 3);
    let saved = place.saved();
    let names: Vec<&str> = saved["classes"].as_array().unwrap().iter().map(|class| class["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Cells/Mill", "Cells/Fast mill", "Twin mill"]);
    assert_eq!(saved["classes"][2]["attributes"]["process_time"], "00:00:03", "a copy has the original's values");

    place.ok("add_folder", json!({ "path": "line.json", "folder": "Spare" }));
    place.ok("move_to_folder", json!({ "path": "line.json", "names": ["Twin mill", "Cells"], "folder": "Spare" }));
    let saved = place.saved();
    let names: Vec<&str> = saved["classes"].as_array().unwrap().iter().map(|class| class["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Spare/Cells/Mill", "Spare/Cells/Fast mill", "Spare/Twin mill"]);
    assert_eq!(saved["classes"][1]["parent"], "Spare/Cells/Mill", "what names a moved class follows it");
    place.ok("remove_classes", json!({ "path": "line.json", "names": ["Spare"], "delete_dependents": true }));
    assert!(place.saved().get("classes").is_none() && place.saved().get("folders").is_none(), "{}", place.saved());
}

#[test]
fn a_folder_alone_leaves_the_rest_of_the_file_as_it_was() {
    let place = Place::new("edits-folders");
    place.ok(
        "add_classes",
        json!({ "path": "line.json", "classes": [
            { "name": "Cells/Mill", "parent": "Station", "attributes": { "process_time": "3" } },
            { "name": "Body", "parent": "MU", "attributes": { "work_plan": [{ "at": "Work", "process_time": "4" }] } }] }),
    );
    let before = place.saved();
    let with = |folders: Value| {
        let mut expected = before.clone();
        expected["folders"] = folders;
        expected
    };
    // The same file as writing the model whole gives, in its one form.
    let as_written_whole = || {
        let other = TempFolder::new("edits-folders-whole");
        let text = place.folder.read("line.json");
        Catalogue::open(Settings::new(&other.path, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": text })).unwrap();
        assert_eq!(other.read("line.json"), text);
    };
    for (folder, kept) in [("Spare", json!(["Spare"])), ("Cells/\"Late\"", json!(["Cells/\"Late\"", "Spare"])), ("Spare/Deep", json!(["Cells/\"Late\"", "Spare/Deep"]))] {
        let added = place.ok("add_folder", json!({ "path": "line.json", "folder": folder }));
        assert_eq!(added["file_hash"], place.hash());
        assert_eq!(place.saved(), with(kept));
        as_written_whole();
    }
    let text = place.folder.read("line.json");
    for (operation, input) in [
        ("add_folder", json!({ "path": "line.json", "folder": "Spare" })),
        ("add_folder", json!({ "path": "line.json", "folder": "Spare//Two" })),
        ("remove_classes", json!({ "path": "line.json", "names": ["Spare"] })),
        ("remove_classes", json!({ "path": "line.json", "names": ["Cells"] })),
    ] {
        assert!(place.agent.call(operation, input.clone()).is_err(), "{operation} {input}");
        assert_eq!(place.folder.read("line.json"), text, "nothing written");
    }
    // Removing one leaves the folder it was in, which it may have been all that named.
    place.ok("remove_classes", json!({ "path": "line.json", "names": ["Spare/Deep"] }));
    assert_eq!(place.saved(), with(json!(["Cells/\"Late\"", "Spare"])));
    place.ok("remove_classes", json!({ "path": "line.json", "names": ["Spare", "Cells/\"Late\""] }));
    assert_eq!(place.saved(), before);
    as_written_whole();
    assert_eq!(place.problems(), 0);
}

#[test]
fn what_a_save_leaves_out_or_sorts_is_never_taken_for_the_users_change() {
    let place = Place::new("edits-kept");
    let user = Catalogue::open(Settings::new(&place.folder.path, Source::Cli)).unwrap();
    // A save leaves out `runs_by_itself` at its default, which is false where something breaks
    // down, and sorts `turns`.
    let user_changes = |operation: &str, mut input: Value| {
        input["path"] = json!("line.json");
        user.set_take_over(true);
        user.call(operation, input.clone()).unwrap_or_else(|error| panic!("{operation} {input}: {error}"));
        user.set_take_over(false);
    };
    user_changes("set_instance_values", json!({ "values": [{ "name": "Work", "attribute": "failures", "value": [{ "name": "Wear", "availability": 0.9, "repair_time": { "constant": "60" } }] }] }));
    place.ok("read_model", json!({ "path": "line.json" }));
    place.ok("add_request", json!({ "path": "line.json", "reason": "one more", "scenarios": [{ "name": "Extra", "runs_by_itself": false }] }));
    user_changes("add_classes", json!({ "classes": [{ "name": "Turning", "parent": "CrossConveyor", "attributes": { "turns": ["left", "front"] } }] }));
    user_changes("add_folder", json!({ "folder": "Spare" }));
    user_changes("add_instances", json!({ "instances": [{ "name": "Store", "class": "Buffer" }] }));
    user_changes("remove_classes", json!({ "names": ["Spare"] }));
    user_changes("move_instances", json!({ "moves": [{ "name": "Store", "position": { "x": 3, "y": 4 } }] }));
    assert_eq!(place.problems(), 0);
    let saved = place.saved();
    assert_eq!(saved["requests"][0]["scenarios"][0], json!({ "name": "Extra" }));
    assert!(saved["requests"][0].get("thread").is_none(), "{}", saved["requests"]);
}

#[test]
fn copying_a_librarys_class_names_the_classes_it_also_copied() {
    let folder = TempFolder::new("edits-library");
    let home = TempFolder::new("edits-library-home");
    home.write(
        "libraries/conveyors/v1/library.json",
        &json!({ "format_version": 1, "name": "conveyors", "version": 1, "classes": [
            { "name": "Lines/Belt", "parent": "Station", "attributes": { "process_time": "4" } },
            { "name": "Lines/Fast belt", "parent": "Lines/Belt", "attributes": { "process_time": "2" } }] })
        .to_string(),
    );
    let open = |source: Source| {
        let mut settings = Settings::new(&folder.path, source);
        settings.home = Some(home.path.clone());
        Catalogue::open(settings).unwrap()
    };
    let text = LINE.replacen("{\"format_version\":3,", "{\"format_version\":3,\"libraries\":{\"conveyors\":1},", 1);
    open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": text })).unwrap();
    let agent = open(Source::Mcp);
    agent.call("claim_model", json!({ "path": "line.json", "goal": "own belts", "doing": "copying a belt" })).unwrap();
    let copied = agent.call("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Quick belt", "copy_of": "conveyors/Lines/Fast belt" }] })).unwrap();
    assert_fits_its_schema(&agent, "add_classes", &copied);
    assert_eq!(copied["also_added"], json!(["Lines/Belt"]), "{copied}");
    let saved: Value = serde_json::from_str(&folder.read("line.json")).unwrap();
    let mut classes: Vec<(&str, &str)> = saved["classes"].as_array().unwrap().iter().map(|class| (class["name"].as_str().unwrap(), class["parent"].as_str().unwrap())).collect();
    classes.sort_unstable();
    assert_eq!(classes, [("Lines/Belt", "Station"), ("Quick belt", "Lines/Belt")], "{saved}");
}

#[test]
fn the_expectations_operations_are_an_agents_only_when_given() {
    let place = Place::new("edits-given");
    let input = json!({ "path": "line.json", "expectations": [{ "id": "e1", "text": "Out.throughput_per_hour since start >= 1/h/h", "scenarios": ["With breakdowns"] }] });
    let refused = place.agent.call("add_expectations", input.clone()).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotAllowed, "{refused}");
    assert!(refused.message.contains("add_request"), "the refusal shows the request instead: {refused}");
    place.agent.give_operations(&["add_expectations".to_string()]);
    place.ok("add_expectations", input);
    assert_eq!(place.saved()["expectations"][0]["id"], "e1");
}

// ---------- Cost ----------

/// What a change operation costs where each call saves the file and works out `valid` over the
/// whole model (spec issue 353, PR E4): one call on the benchmark's model of 429 copies of the demo
/// (6,006 objects), an undo and a whole write of it, and a model built in five calls, the
/// owner's battery line of the trials of 2026-12-02 when `CRABSIM_BATTERY_LINE` names its file,
/// else the demo. Timing only, so on demand in release:
/// `cargo test --release -p crabsim-catalogue --test edits -- --ignored --nocapture`.
#[test]
#[ignore]
fn the_change_operations_on_6006_objects_and_a_line_built_in_five_calls() {
    let median = |mut times: Vec<std::time::Duration>| {
        times.sort();
        (times[times.len() / 2], times[0])
    };
    let place = Place::new("edits-large");
    let large = common::copies_of_the_demo(429);
    let user = Catalogue::open(Settings::new(&place.folder.path, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "large.json", "text": large })).unwrap();
    place.ok("claim_model", json!({ "path": "large.json", "goal": "timing", "doing": "timing" }));
    let times = (0..7)
        .map(|n| {
            let start = std::time::Instant::now();
            place.ok("set_instance_values", json!({ "path": "large.json", "values": [{ "name": "Copy 200: Station 2", "attribute": "process_time", "value": format!("0:{}", 20 + n) }] }));
            start.elapsed()
        })
        .collect();
    let (middle, fastest) = median(times);
    println!("6,006 objects ({} bytes), an agent's set_instance_values of one value: median {middle:?} of 7, fastest {fastest:?}", large.len());
    place.ok("release_model", json!({ "path": "large.json" }));
    let times = (0..7)
        .map(|n| {
            let start = std::time::Instant::now();
            user.call("set_instance_values", json!({ "path": "large.json", "values": [{ "name": "Copy 200: Station 2", "attribute": "process_time", "value": format!("0:{}", 40 + n) }] })).unwrap();
            start.elapsed()
        })
        .collect();
    let (middle, fastest) = median(times);
    println!("the same, the user's set_instance_values: median {middle:?} of 7, fastest {fastest:?}");
    let times = (0..7)
        .map(|_| {
            let start = std::time::Instant::now();
            user.call("undo_model", json!({ "path": "large.json" })).unwrap();
            start.elapsed()
        })
        .collect();
    let (middle, fastest) = median(times);
    println!("the same, the user's undo_model of one step: median {middle:?} of 7, fastest {fastest:?}");
    let times = (0..7)
        .map(|n| {
            let text = large.replacen("429 copies", &format!("{n}: 429 copies"), 1);
            let start = std::time::Instant::now();
            user.call("write_model", json!({ "path": "large.json", "text": text, "overwrite": true })).unwrap();
            start.elapsed()
        })
        .collect();
    let (middle, fastest) = median(times);
    println!("the same, written whole by write_model: median {middle:?} of 7, fastest {fastest:?}");

    // What else saves it: each call's time, and the fastest.
    let mut rest: std::collections::BTreeMap<&str, Vec<std::time::Duration>> = Default::default();
    let mut timed = |who: &Catalogue, what: &'static str, name: &str, input: Value| {
        let start = std::time::Instant::now();
        who.call(name, input).unwrap_or_else(|error| panic!("{what}: {error}"));
        rest.entry(what).or_default().push(start.elapsed());
    };
    let path = || json!({ "path": "large.json" });
    for n in 0..7 {
        place.ok("claim_model", json!({ "path": "large.json", "goal": "timing", "doing": "timing" }));
        place.ok("set_instance_values", json!({ "path": "large.json", "values": [{ "name": "Copy 200: Station 2", "attribute": "process_time", "value": format!("0:{}", 20 + n) }] }));
        timed(&place.agent, "an agent's undo_model", "undo_model", path());
        place.ok("add_request", json!({ "path": "large.json", "reason": "timing", "drafts": [{ "text": "Copy 1: Drain.throughput_per_hour since start >= 1/h", "scenarios": ["With breakdowns"] }] }));
        timed(&user, "answer_request", "answer_request", json!({ "path": "large.json", "request": format!("r{}", n + 1), "answer": "decline", "comment": "timing" }));
        let text = place.folder.read("large.json").replacen("429 copies", &format!("{n}: 429 copies"), 1);
        place.folder.write("large.json", &text);
        timed(&place.agent, "an agent's adopt_model", "adopt_model", path());
        place.ok("release_model", path());
        timed(&user, "copy_model", "copy_model", json!({ "from": "large.json", "to": "copy.json" }));
        timed(&user, "delete_model", "delete_model", json!({ "path": "copy.json" }));
    }
    for (what, times) in rest {
        let (middle, fastest) = median(times);
        println!("the same, {what}: median {middle:?} of 7, fastest {fastest:?}");
    }

    let (line, what) = match std::env::var("CRABSIM_BATTERY_LINE") {
        Ok(path) => (std::fs::read_to_string(path).unwrap(), "the battery line"),
        Err(_) => (common::demo_text(), "the demo"),
    };
    let line: Value = serde_json::from_str(&line).unwrap();
    let field = |name: &str| line[name].as_array().cloned().unwrap_or_default();
    let classes = field("classes");
    let instances: Vec<Value> = field("instances")
        .into_iter()
        .map(|mut instance| {
            instance.as_object_mut().unwrap().remove("stream");
            instance
        })
        .collect();
    // Numbered by crabsim as they come, as an agent adding a line's connections would leave them.
    let connections: Vec<Value> = field("connections")
        .into_iter()
        .map(|mut connection| {
            for number in ["exit", "entrance"] {
                connection.as_object_mut().unwrap().remove(number);
            }
            connection
        })
        .collect();
    let description = line["description"].as_str().unwrap_or("a line").to_string();
    let (first, second) = instances.split_at(instances.len() / 2);
    let empty = r#"{"format_version":3,"instances":[]}"#;
    let mut five = Vec::new();
    for round in 0..5 {
        let path = format!("five-{round}.json");
        user.call("write_model", json!({ "path": path, "text": empty })).unwrap();
        place.ok("claim_model", json!({ "path": path, "goal": "timing", "doing": "timing" }));
        let start = std::time::Instant::now();
        place.ok("add_classes", json!({ "path": path, "classes": classes }));
        place.ok("add_instances", json!({ "path": path, "instances": first }));
        place.ok("add_instances", json!({ "path": path, "instances": second }));
        place.ok("connect", json!({ "path": path, "connections": connections }));
        let last = place.ok("set_model_description", json!({ "path": path, "description": description }));
        five.push(start.elapsed());
        assert_eq!(last["problems"], 0, "{what} built in five calls: {last}");
    }
    let (five, fastest) = median(five);
    println!("{what}, {} instances: five calls median {five:?} of 5, fastest {fastest:?}", instances.len());
}

#[test]
fn the_window_keeps_no_new_problems_where_the_cli_user_saves_any() {
    let place = Place::new("edits-window");
    place.agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    let mistake = json!({ "path": "line.json", "commands": "set Work.capacity 0" });
    let window = Catalogue::open(Settings::new(&place.folder.path, Source::Ui)).unwrap();
    let refused = window.call("run_commands", mistake.clone()).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::InvalidModel, "{refused}");
    let refused = window.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "capacity", "value": 0 }] })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::InvalidModel, "{refused}");
    drop(window);
    let cli = Catalogue::open(Settings::new(&place.folder.path, Source::Cli)).unwrap();
    let saved = cli.call("run_commands", mistake).unwrap();
    assert_eq!((&saved["valid"], &saved["problems"]), (&json!(false), &json!(1)), "{saved}");
}

#[test]
fn a_connection_that_can_never_be_right_is_refused_for_everyone() {
    let place = Place::new("edits-never");
    // A class derived from Drain is a Drain.
    place.ok("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Scrap", "parent": "Drain" }] }));
    place.ok("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Bin", "class": "Scrap", "position": { "x": 6, "y": 3 } }] }));
    place.ok("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Cell", "parent": "Station" }] }));
    place.ok("change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "Cell" }] }));
    let before = place.saved();
    let never = [
        (json!({ "from": "Out", "to": "Work" }), "`Out` is a Drain, which takes MUs out of the model, so no connection can leave it"),
        (json!({ "from": "Bin", "to": "Work" }), "`Bin` is a Drain"),
        (json!({ "from": "Work", "to": "In" }), "`In` is a Source, which creates MUs and can't take any in"),
        (json!({ "from": "Work", "to": "Work" }), "an object can't be its own successor"),
    ];
    let refuse = |catalogue: &Catalogue| {
        for (connection, why) in &never {
            let input = json!({ "path": "line.json", "connections": [{ "from": "Work", "to": "Bin" }, connection] });
            let refused = catalogue.call("connect", input).unwrap_err();
            assert!(refused.message.contains(why), "{refused}");
            assert_eq!(place.saved(), before, "nothing is written");
        }
        let refused = catalogue.call("run_commands", json!({ "path": "line.json", "commands": "connect Out > Work" })).unwrap_err();
        assert!(refused.message.contains("is a Drain"), "{refused}");
    };
    refuse(&place.agent);

    // Nor does a class changed to a Drain's, an instance added with successors, a whole text or
    // an adopted file make one: a model may have problems between calls, but never this.
    for (name, input) in [
        ("change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "Drain" }] })),
        ("set_parent", json!({ "path": "line.json", "classes": [{ "name": "Cell", "parent": "Drain" }] })),
        ("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Bin 2", "class": "Scrap", "position": { "x": 9, "y": 3 }, "successors": ["Out"] }] })),
    ] {
        let refused = place.agent.call(name, input).unwrap_err();
        assert!(refused.message.contains("can never be right") || refused.message.contains("is a Drain, which takes MUs out of the model"), "{name}: {refused}");
        assert_eq!(place.saved(), before, "{name}");
    }
    let mut text = before.clone();
    text["connections"].as_array_mut().unwrap().push(json!({ "from": "Out", "to": "Bin" }));
    let written = place.agent.call("write_model", json!({ "path": "line.json", "text": text.to_string(), "overwrite": true })).unwrap_err();
    assert!(written.message.contains("`Out` is a Drain, which takes MUs out of the model, so no connection can leave it, as `Out` > `Bin` does"), "{written}");
    std::fs::write(place.folder.join("line.json"), text.to_string()).unwrap();
    let adopted = place.agent.call("adopt_model", json!({ "path": "line.json" })).unwrap_err();
    assert!(adopted.message.contains("can never be right"), "{adopted}");
    std::fs::write(place.folder.join("line.json"), serde_json::to_string_pretty(&before).unwrap()).unwrap();
    place.ok("adopt_model", json!({ "path": "line.json" }));

    // The user too.
    place.ok("release_model", json!({ "path": "line.json" }));
    refuse(&Catalogue::open(Settings::new(&place.folder.path, Source::Cli)).unwrap());
}
