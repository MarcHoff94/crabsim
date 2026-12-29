//! A model file with problems through the catalogue (ADR 0041, spec issue 353, PR E2): the change
//! core works on its JSON, saving a result with no new problem in the fixed form; renames name the
//! lines they couldn't be carried into; the reading operations answer from what can be read; the
//! agreed lines stay guarded; `call_together` makes several calls one step; and every operation
//! taking a model's path has chosen what it does with such a file.

mod common;

use common::{Setup, TempFolder, assert_fits_its_schema};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{Value, json};

/// A line whose Station `Work` names a class that isn't there: one problem.
const BROKEN: &str = r#"{"format_version":4,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"CNC mil","position":{"x":3,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

fn broken(setup: &Setup, path: &str) {
    setup.ok(
        "write_model",
        json!({ "path": path, "text": BROKEN, "overwrite": true }),
    );
}

fn problems(setup: &Setup, path: &str) -> Vec<String> {
    let valid = setup.ok("validate_model", json!({ "path": path }));
    valid["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["message"].as_str().unwrap().to_string())
        .collect()
}

fn file(setup: &Setup, path: &str) -> Value {
    serde_json::from_str(&setup.folder.read(path)).unwrap()
}

#[test]
fn a_file_with_problems_is_changed_when_the_changes_add_no_problem_and_saved_in_its_fixed_form() {
    let setup = Setup::new("problems-change");
    broken(&setup, "line.json");
    assert_eq!(problems(&setup, "line.json").len(), 1);

    // A change that adds no problem is saved, the file keeping the one it had, in its fixed form.
    let changed = setup.edits(json!({ "path": "line.json", "changes": [
        { "change": "set_attribute", "target": { "instance": "Out" }, "attribute": "description", "value": "shipping" },
        { "change": "add_instance", "name": "Spare", "class": "Station", "position": { "x": 3, "y": 3 } }
    ] }));
    assert_eq!(changed["changes"], 2);
    let text = setup.folder.read("line.json");
    assert_eq!(
        text,
        crabsim_model::fixed_form(serde_json::from_str(&text).unwrap()),
        "saved in the fixed form"
    );
    let saved = file(&setup, "line.json");
    assert_eq!(
        saved["instances"][2]["attributes"]["description"],
        "shipping"
    );
    // Every instance has its stream, the new one too.
    let streams: Vec<u64> = saved["instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|instance| instance["stream"].as_u64().expect("a stream"))
        .collect();
    assert_eq!(streams, [0, 1, 2, 3], "{saved}");
    assert_eq!(problems(&setup, "line.json").len(), 1);

    // One that adds a problem is refused, saying it is new, and nothing is written.
    let before = setup.folder.read("line.json");
    let refused = setup.edits_err(json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "instance": "In" }, "attribute": "interval", "value": "soon" }] }));
    assert_eq!(refused["kind"], "invalid_model", "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("it didn't have before"),
        "{refused}"
    );
    assert_eq!(
        refused["problems"].as_array().unwrap().len(),
        1,
        "only the new problem: {refused}"
    );
    assert_eq!(setup.folder.read("line.json"), before);

    // A change that can't apply is named and nothing is written, as on a valid file.
    let missing = setup.edits_err(json!({ "path": "line.json", "changes": [{ "change": "remove_instance", "name": "Nowhere" }] }));
    assert!(
        missing["message"]
            .as_str()
            .unwrap()
            .contains("calls/0 names/0 (Nowhere)"),
        "{missing}"
    );
    assert!(
        missing
            .get("problems")
            .is_none_or(|problems| problems.as_array().unwrap().is_empty()),
        "the file's own problem isn't the change's: {missing}"
    );

    // Mending the problem makes the file valid again, saved as a valid model is.
    setup.edits(json!({ "path": "line.json", "changes": [{ "change": "set_class", "name": "Work", "class": "Station" }] }));
    assert!(problems(&setup, "line.json").is_empty());

    // Disconnect, add and connect across three calls, the model having problems in between.
    setup.edits(json!({ "path": "line.json", "changes": [{ "change": "disconnect", "from": "Work", "to": "Out" }] }));
    setup.ok(
        "run_commands",
        json!({ "path": "line.json", "commands": "add Station as Check" }),
    );
    setup.edits(json!({ "path": "line.json", "changes": [
        { "change": "connect", "from": "Work", "to": "Check" }, { "change": "connect", "from": "Check", "to": "Out" }
    ] }));
    assert!(
        problems(&setup, "line.json").is_empty(),
        "{:?}",
        problems(&setup, "line.json")
    );
}

#[test]
fn a_file_with_problems_that_changes_cant_work_on_is_refused_naming_write_model() {
    let setup = Setup::new("problems-shape");
    for (text, why) in [
        ("not JSON at all", "isn't JSON"),
        (
            &BROKEN.replace("\"format_version\":4", "\"format_version\":2") as &str,
            "format version 5",
        ),
        (
            &BROKEN.replace("\"connections\":[", "\"connections\":[7,") as &str,
            "`/connections`",
        ),
    ] {
        setup.folder.write("odd.json", text);
        setup.ok("adopt_model", json!({ "path": "odd.json" }));
        let refused = setup.edits_err(json!({ "path": "odd.json", "changes": [{ "change": "set_model_description", "description": "x" }] }));
        let message = refused["message"].as_str().unwrap();
        assert!(
            message.contains(why) && message.contains("write_model"),
            "{why}: {refused}"
        );
    }
}

#[test]
fn a_rename_in_a_file_with_problems_names_the_lines_it_couldnt_be_carried_into() {
    let setup = Setup::new("problems-rename");
    let text = BROKEN.replacen(
        "{\"format_version\":4,",
        r#"{"format_version":4,"scenarios":[{"name":"Without breakdowns"}],"expectations":[
      {"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","scenarios":["Without breakdowns"]},
      {"id":"e2","text":"Out.throughput since nonsense","scenarios":["Without breakdowns"]}],"#,
        1,
    );
    setup.ok(
        "write_model",
        json!({ "path": "line.json", "text": text, "overwrite": true }),
    );
    let renamed = setup.edits(json!({ "path": "line.json", "changes": [{ "change": "rename_instance", "name": "Out", "to": "Shipping" }] }));
    assert_eq!(
        renamed["not_renamed"],
        json!([{ "pointer": "/expectations/1/text", "text": "Out.throughput since nonsense" }]),
        "{renamed}"
    );
    let saved = file(&setup, "line.json");
    assert_eq!(
        saved["expectations"][0]["text"],
        "Shipping.throughput_per_hour since start >= 300/h"
    );
    assert_eq!(saved["connections"][1]["to"], "Shipping");
}

/// A line whose class `Mills/Mill` has a process time that can't be read, `Work` being one, and
/// whose Station `Test` has one too and is fed from the Drain: three problems, each naming what has
/// it.
const NAMED: &str = r#"{"format_version":4,"classes":[
  {"name":"Mills/Mill","parent":"Station","attributes":{"process_time":"soon"}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"Mills/Mill","position":{"x":3,"y":0}},
  {"name":"Test","class":"Station","position":{"x":3,"y":3},"attributes":{"process_time":"soon"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1},
  {"from":"Test","to":"Nowhere","exit":1,"entrance":1}]}"#;

#[test]
fn renaming_what_has_a_problem_keeps_the_problem_under_its_new_name() {
    let setup = Setup::new("problems-renamed");
    // Its values of the wrong type, which no operation saves, came in from outside crabsim.
    setup.folder.write("line.json", NAMED);
    setup.ok("adopt_model", json!({ "path": "line.json" }));
    let before = problems(&setup, "line.json").len();
    assert!(before >= 2, "{:?}", problems(&setup, "line.json"));
    for change in [
        json!({ "change": "rename_instance", "name": "Test", "to": "Check" }),
        json!({ "change": "rename_class", "name": "Mills/Mill", "to": "Mills/Big mill" }),
        json!({ "change": "rename_folder", "folder": "Mills", "to": "Machines" }),
    ] {
        setup.ok("edit_model", json!({ "path": "line.json", "changes": [change] }));
        assert_eq!(problems(&setup, "line.json").len(), before, "the same problems after {change}");
    }
    let saved = file(&setup, "line.json");
    assert_eq!(saved["instances"][2]["name"], "Check");
    assert_eq!(saved["classes"][0]["name"], "Machines/Big mill");
    // A rename that makes a problem of its own is still refused: a name already taken.
    let taken = setup.error("edit_model", json!({ "path": "line.json", "changes": [{ "change": "rename_instance", "name": "Check", "to": "Work" }] }));
    assert!(taken.to_string().contains("Work"), "{taken}");
}

#[test]
fn the_reading_operations_answer_from_what_can_be_read() {
    let setup = Setup::new("problems-reading");
    broken(&setup, "line.json");

    // get_attributes for what has a sound chain of classes, else saying which class is missing.
    let out = setup.ok(
        "get_attributes",
        json!({ "path": "line.json", "target": { "instance": "Out" } }),
    );
    assert_eq!(out["chain"], json!(["Drain"]), "{out}");
    let work = setup.err(
        "get_attributes",
        json!({ "path": "line.json", "target": { "instance": "Work" } }),
    );
    assert!(
        work["message"]
            .as_str()
            .unwrap()
            .contains("no class called `CNC mil`"),
        "{work}"
    );

    // query_model's structure questions, saying how many problems the model has.
    let neighbours = setup.ok(
        "query_model",
        json!({ "path": "line.json", "query": { "kind": "neighbours", "name": "Work" } }),
    );
    assert_eq!(neighbours["model_problems"], 1, "{neighbours}");
    assert_eq!(neighbours["successors"][0]["name"], "Out", "{neighbours}");
    for query in [
        json!({ "kind": "upstream", "name": "Out" }),
        json!({ "kind": "paths", "from": "In", "to": "Out" }),
        json!({ "kind": "subgraph_around", "name": "Work" }),
        json!({ "kind": "find_instances", "class": "Station" }),
        json!({ "kind": "class_tree" }),
    ] {
        let answer = setup.ok(
            "query_model",
            json!({ "path": "line.json", "query": query }),
        );
        assert_eq!(answer["model_problems"], 1, "{query}: {answer}");
    }
    // Those following MUs by their class are refused.
    for query in [
        json!({ "kind": "distribution", "name": "In" }),
        json!({ "kind": "mix", "to": "Out" }),
        json!({ "kind": "paths", "from": "In", "to": "Out", "mu_class": "MU" }),
    ] {
        let refused = setup.err(
            "query_model",
            json!({ "path": "line.json", "query": query }),
        );
        assert_eq!(refused["kind"], "invalid_model", "{query}: {refused}");
    }

    // list_models gives each model's problems when asked, and validates none.
    setup.ok("write_model", json!({ "path": "fine.json", "text": BROKEN.replace("CNC mil", "Station"), "overwrite": true }));
    let listed = setup.ok("list_models", json!({ "with_problems": true }));
    assert_eq!(
        listed["problems"],
        json!([{ "path": "fine.json", "problems": 0 }, { "path": "line.json", "problems": 1 }]),
        "{listed}"
    );
    assert!(setup.ok("list_models", json!({})).get("problems").is_none());
}

#[test]
fn the_user_answers_a_request_in_a_file_with_problems() {
    let setup = Setup::new("problems-answer");
    let text = BROKEN.replacen("{\"format_version\":4,", r#"{"format_version":4,"requests":[
      {"id":"r1","reason":"a check","agent":"claude-code","drafts":[{"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","scenarios":["Without breakdowns"]}]}],"#, 1);
    setup.ok(
        "write_model",
        json!({ "path": "line.json", "text": text, "overwrite": true }),
    );
    setup.ok(
        "answer_request",
        json!({ "path": "line.json", "request": "r1", "answer": "accept" }),
    );
    let saved = file(&setup, "line.json");
    assert_eq!(saved["expectations"][0]["id"], "e1", "{saved}");
    assert_eq!(saved["requests"][0]["state"], "accepted", "{saved}");
    assert_eq!(
        saved["instances"][1]["class"], "CNC mil",
        "the rest as it was"
    );
}

#[test]
fn an_agreed_line_stays_guarded_in_a_file_with_problems_and_may_be_mended() {
    let folder = TempFolder::new("problems-agreed");
    let open = |source| Catalogue::open(Settings::new(&folder.path, source)).unwrap();
    let (user, agent) = (open(Source::Cli), open(Source::Mcp));
    let text = BROKEN.replacen("{\"format_version\":4,", r#"{"format_version":4,"scenarios":[{"name":"Without breakdowns"}],"expectations":[{"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","scenarios":["Without breakdowns"]}],"#, 1);
    user.call(
        "write_model",
        json!({ "path": "line.json", "text": text, "overwrite": true }),
    )
    .unwrap();
    agent
        .call(
            "claim_model",
            json!({ "path": "line.json", "goal": "x", "doing": "y" }),
        )
        .unwrap();

    // Removing what an agreed line names stays refused as changing what was agreed, though an
    // agent's change is saved whatever problems it leaves (spec issue 353, PR E4).
    let removed = agent.call("remove_instances", json!({ "path": "line.json", "names": ["Out"] })).unwrap_err().to_json();
    assert_eq!(removed["kind"], "agreed", "{removed}");
    assert!(removed["message"].as_str().unwrap().contains("names/0 (Out)"), "{removed}");
    // The window, keeping no new problems, is refused it for the problem it would make.
    user.set_no_new_problems(true);
    user.set_take_over(true);
    let by_hand = user.call("remove_instances", json!({ "path": "line.json", "names": ["Out"] })).unwrap_err().to_json();
    assert_eq!(by_hand["kind"], "invalid_model", "{by_hand}");
    assert_eq!(by_hand["problems"][0]["pointer"], "/expectations/0/text", "{by_hand}");
    user.set_no_new_problems(false);
    user.set_take_over(false);
    agent
        .call("release_model", json!({ "path": "line.json" }))
        .unwrap();

    // Once the user wrote it without `Out`, adding it back mends the line rather than changing it,
    // and adding something else under its name is the same mending.
    let without = BROKEN
        .replace(
            r#",
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}"#,
            "",
        )
        .replace(
            r#",
  {"from":"Work","to":"Out","exit":1,"entrance":1}"#,
            "",
        );
    let without = without.replacen("{\"format_version\":4,", r#"{"format_version":4,"scenarios":[{"name":"Without breakdowns"}],"expectations":[{"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","scenarios":["Without breakdowns"]}],"#, 1);
    user.call(
        "write_model",
        json!({ "path": "line.json", "text": without, "overwrite": true }),
    )
    .unwrap();
    agent
        .call(
            "claim_model",
            json!({ "path": "line.json", "goal": "x", "doing": "y" }),
        )
        .unwrap();
    agent
        .call("read_model", json!({ "path": "line.json" }))
        .unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_instance", "name": "Out", "class": "Drain", "position": { "x": 6, "y": 0 } }] })).unwrap();
    // The mended line is guarded again.
    let removed = agent.call("remove_instances", json!({ "path": "line.json", "names": ["Out"] })).unwrap_err().to_json();
    assert_eq!(removed["kind"], "agreed", "{removed}");
}

#[test]
fn call_together_makes_several_calls_one_write_and_one_step() {
    let setup = Setup::new("together");
    setup.ok("write_model", json!({ "path": "line.json", "text": BROKEN.replace("CNC mil", "Station"), "overwrite": true }));
    let together = setup
        .catalogue
        .call_together("line.json", vec![
            ("add_instances".to_string(), json!({ "path": "line.json", "instances": [{ "name": "Check", "class": "Station", "position": { "x": 4, "y": 2 } }] })),
            ("run_commands".to_string(), json!({ "path": "line.json", "commands": "disconnect Work > Out; connect Work > Check; connect Check > Out" })),
        ])
        .unwrap();
    assert_eq!(together["changed"], 4, "{together}");
    assert_eq!((&together["valid"], &together["problems"]), (&json!(true), &json!(0)), "{together}");
    let history = setup.ok("get_history", json!({ "path": "line.json" }));
    assert_eq!(
        history["entries"].as_array().unwrap().len(),
        1,
        "a new file has no history, then one step: {history:#}"
    );
    setup.ok("undo_model", json!({ "path": "line.json" }));
    assert!(
        file(&setup, "line.json")["instances"]
            .as_array()
            .unwrap()
            .iter()
            .all(|instance| instance["name"] != "Check")
    );

    // Nothing is written when one call can't apply.
    let before = setup.folder.read("line.json");
    let refused = setup
        .catalogue
        .call_together("line.json", vec![
            ("add_instances".to_string(), json!({ "path": "line.json", "instances": [{ "name": "Check", "class": "Station" }] })),
            ("run_commands".to_string(), json!({ "path": "line.json", "commands": "connect Nowhere > Out" })),
        ])
        .unwrap_err();
    assert!(
        refused.message.contains("calls/1 (run_commands)"),
        "{refused}"
    );
    assert_eq!(setup.folder.read("line.json"), before);
    // A change that can't apply is named by its call and its place in it.
    let refused = setup
        .catalogue
        .call_together("line.json", vec![
            ("rename_instance".to_string(), json!({ "path": "line.json", "name": "Work", "to": "Mill" })),
            ("connect".to_string(), json!({ "path": "line.json", "connections": [{ "from": "Mill", "to": "Nowhere" }] })),
        ])
        .unwrap_err();
    assert!(refused.message.contains("calls/1 connections/0 (Mill > Nowhere)"), "{refused}");
    for (operation, why) in [("read_model", "carries out the change operations"), ("connect", "isn't connect's input")] {
        let refused = setup.catalogue.call_together("line.json", vec![(operation.to_string(), json!({ "path": "line.json" , "names": [] }))]).unwrap_err();
        assert!(refused.message.contains(why), "{refused}");
    }
    // A draft of a library changes two files, so it goes alone.
    let refused = setup.catalogue.call_together("line.json", vec![("add_folder".to_string(), json!({ "path": "line.json", "folder": "Cells", "library": "robots" }))]).unwrap_err();
    assert!(refused.message.contains("goes in a call of its own"), "{refused}");
    assert_eq!(setup.folder.read("line.json"), before);
    // Only the user's front-ends call it.
    let agent = Catalogue::open(Settings::new(&setup.folder.path, Source::Mcp)).unwrap();
    assert!(
        agent
            .call_together(
                "line.json",
                vec![(
                    "remove_instances".to_string(),
                    json!({ "path": "line.json", "names": [] })
                )]
            )
            .is_err()
    );
}

/// What an operation taking a model's path does with a file with problems (spec issue 353).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    /// It works.
    Works,
    /// It may be refused, but never for the file's problems.
    NotForProblems,
    /// It is refused with the problems.
    Refuses,
}

#[test]
fn every_operation_taking_a_model_s_path_has_chosen_what_it_does_with_a_file_with_problems() {
    use Row::*;
    let setup = Setup::new("problems-every");
    let text = BROKEN.replacen(
        "{\"format_version\":4,",
        r#"{"format_version":4,"requests":[{"id":"r1","reason":"a check","agent":"claude-code"}],"#,
        1,
    );
    setup.ok(
        "write_model",
        json!({ "path": "line.json", "text": text, "overwrite": true }),
    );
    setup.folder.write("layouts/hall 3.json", "{ \"layout_version\": 1 }");
    let agent = Catalogue::open(Settings::new(&setup.folder.path, Source::Mcp)).unwrap();
    let path = json!("line.json");
    // In the order they are called, each with whether an agent calls it.
    let table: Vec<(&str, Value, Row, bool)> = vec![
        ("validate_model", json!({ "path": path }), Works, false),
        ("read_model", json!({ "path": path }), Works, false),
        ("describe_model", json!({ "path": path }), Works, false),
        ("get_status", json!({ "path": path }), Works, false),
        (
            "get_attributes",
            json!({ "path": path, "target": { "instance": "Out" } }),
            Works,
            false,
        ),
        (
            "query_model",
            json!({ "path": path, "query": { "kind": "neighbours", "name": "Work" } }),
            Works,
            false,
        ),
        ("get_editors", json!({ "path": path }), Works, false),
        ("get_history", json!({ "path": path }), Works, false),
        ("get_code", json!({ "path": path }), Works, false),
        (
            "get_library",
            json!({ "path": path, "library": "crabsim" }),
            Works,
            false,
        ),
        (
            "run_commands",
            json!({ "path": path, "commands": "set Out.description shipping" }),
            Works,
            false,
        ),
        // The change operations (spec issue 353, PR E4), each saving whatever problems it leaves.
        ("add_instances", json!({ "path": path, "instances": [{ "name": "Spare", "class": "Station", "position": { "x": 3, "y": 3 } }] }), Works, false),
        ("move_instances", json!({ "path": path, "moves": [{ "name": "Spare", "position": { "x": 4, "y": 3 } }] }), Works, false),
        ("rename_instance", json!({ "path": path, "name": "Spare", "to": "Spare 2" }), Works, false),
        ("change_class", json!({ "path": path, "instances": [{ "name": "Spare 2", "class": "Buffer" }] }), Works, false),
        ("set_instance_values", json!({ "path": path, "values": [{ "name": "Out", "attribute": "description", "value": "shipping" }] }), Works, false),
        ("connect", json!({ "path": path, "connections": [{ "from": "Spare 2", "to": "Out" }] }), Works, false),
        ("set_connection", json!({ "path": path, "from": "Spare 2", "to": "Out", "description": "spare" }), Works, false),
        ("disconnect", json!({ "path": path, "connections": [{ "from": "Spare 2", "to": "Out" }] }), Works, false),
        ("remove_instances", json!({ "path": path, "names": ["Spare 2"] }), Works, false),
        ("set_model_description", json!({ "path": path, "description": "x" }), Works, false),
        ("use_layout", json!({ "path": path, "layout": "hall 3" }), Works, false),
        // Of a layout's path alone, so a model's is refused as no layout.
        ("get_layouts", json!({ "path": path }), NotForProblems, false),
        ("set_layout", json!({ "path": path }), NotForProblems, false),
        ("read_drawing", json!({ "path": path }), NotForProblems, false),
        ("add_folder", json!({ "path": path, "folder": "Cells" }), Works, false),
        ("add_classes", json!({ "path": path, "classes": [{ "name": "Cells/Mill", "parent": "Station" }, { "name": "Cells/Lathe", "parent": "Cells/Mill" }] }), Works, false),
        ("set_class_values", json!({ "path": path, "values": [{ "name": "Cells/Mill", "attribute": "process_time", "value": "10" }] }), Works, false),
        ("set_enums", json!({ "path": path, "enums": [{ "name": "Colour", "words": ["red", "blue"] }] }), Works, false),
        ("rename_enum", json!({ "path": path, "name": "Colour", "to": "Paint" }), Works, false),
        ("set_parent", json!({ "path": path, "classes": [{ "name": "Cells/Lathe", "parent": "Station" }] }), Works, false),
        ("rename_class", json!({ "path": path, "name": "Cells/Lathe", "to": "Cells/Big lathe" }), Works, false),
        ("move_to_folder", json!({ "path": path, "names": ["Cells/Big lathe"], "folder": "" }), Works, false),
        ("remove_classes", json!({ "path": path, "names": ["Cells", "Big lathe"], "delete_dependents": true }), Works, false),
        ("add_instances", json!({ "path": path, "instances": [{ "name": "Times", "class": "Table", "attributes": { "columns": [{ "name": "Part", "type": "String" }, { "name": "Time", "type": "Time" }] } }] }), Works, false),
        ("add_rows", json!({ "path": path, "table": "Times", "rows": [["Frame", "45s"], ["Lid", "20s"]] }), Works, false),
        ("set_cells", json!({ "path": path, "table": "Times", "cells": [{ "column": "Time", "row": "#2", "value": "25s" }] }), Works, false),
        ("get_rows", json!({ "path": path, "table": "Times" }), Works, false),
        ("write_rows", json!({ "path": path, "table": "Times", "file": "times.csv" }), Works, false),
        ("sort_rows", json!({ "path": path, "table": "Times", "by": ["Time"] }), Works, false),
        ("remove_rows", json!({ "path": path, "table": "Times", "rows": ["#1"] }), Works, false),
        ("add_scenario", json!({ "path": path, "name": "Slow" }), Works, false),
        ("set_scenario", json!({ "path": path, "name": "Slow", "length": "2d" }), Works, false),
        ("remove_scenario", json!({ "path": path, "name": "Slow" }), Works, false),
        ("add_expectations", json!({ "path": path, "expectations": [{ "id": "e1", "text": "Out.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"] }] }), Works, false),
        ("set_expectation", json!({ "path": path, "id": "e1", "text": "Out.throughput_per_hour since start >= 2/h" }), Works, false),
        ("remove_expectations", json!({ "path": path, "ids": ["e1"] }), Works, false),
        ("set_stream", json!({ "path": path, "name": "In", "stream": 3 }), Works, false),
        ("undo_model", json!({ "path": path }), Works, false),
        ("redo_model", json!({ "path": path }), Works, false),
        (
            "write_code",
            json!({ "path": path, "module": "helper", "file": "src/lib.rs", "text": "use crabsim_guest::*;\n\nfn a() {}\n" }),
            Works,
            false,
        ),
        (
            "edit_code",
            json!({ "path": path, "module": "helper", "file": "src/lib.rs", "edits": [{ "old": "fn a", "new": "fn b" }] }),
            Works,
            false,
        ),
        (
            "undo_code",
            json!({ "path": path, "module": "helper", "file": "src/lib.rs" }),
            Works,
            false,
        ),
        (
            "adopt_code",
            json!({ "path": path, "module": "helper", "file": "src/lib.rs" }),
            NotForProblems,
            false,
        ),
        ("build_code", json!({ "path": path }), NotForProblems, false),
        (
            "start_run",
            json!({ "model": path, "length": "1h" }),
            Refuses,
            false,
        ),
        ("run_scenarios", json!({ "path": path }), Refuses, false),
        ("debug_start", json!({ "path": path }), Refuses, false),
        ("draw_model", json!({ "path": path }), Works, false),
        (
            "export_model",
            json!({ "path": path, "format": "graphml" }),
            Refuses,
            false,
        ),
        (
            "use_library",
            json!({ "path": path, "library": "sorting", "version": 1 }),
            Refuses,
            false,
        ),
        (
            "copy_model",
            json!({ "from": path, "to": "copy.json" }),
            Works,
            false,
        ),
        (
            "adopt_model",
            json!({ "path": path }),
            NotForProblems,
            false,
        ),
        ("take_model", json!({ "path": path }), Works, false),
        ("release_model", json!({ "path": path }), Works, false),
        (
            "claim_model",
            json!({ "path": path, "goal": "x", "doing": "y" }),
            Works,
            true,
        ),
        ("add_request", json!({ "path": path, "reason": "a faster line", "drafts": [{ "id": "d1", "text": "Out.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"] }] }), Works, true),
        ("revise_request", json!({ "path": path, "id": "r2", "reason": "a faster line, soon" }), Works, true),
        ("add_draft", json!({ "path": path, "request": "r2", "draft": { "id": "d2", "text": "Out.throughput_per_hour since start >= 2/h", "scenarios": ["Without breakdowns"] } }), Works, true),
        ("set_draft", json!({ "path": path, "request": "r2", "id": "d2", "draft": { "text": "Out.throughput_per_hour since start >= 3/h" } }), Works, true),
        ("remove_draft", json!({ "path": path, "request": "r2", "id": "d2" }), Works, true),
        ("withdraw_request", json!({ "path": path, "id": "r2" }), Works, true),
        (
            "wait_for_answer",
            json!({ "path": path, "wait_s": 1 }),
            Works,
            true,
        ),
        ("revoke_claim", json!({ "path": path }), Works, false),
        (
            "take_answers",
            json!({ "path": path, "agent": "claude-code" }),
            Works,
            false,
        ),
        (
            "answer_request",
            json!({ "path": path, "request": "r1", "answer": "decline", "comment": "not now" }),
            Works,
            false,
        ),
        (
            "write_model",
            json!({ "path": path, "text": text, "overwrite": true }),
            Works,
            false,
        ),
        // Refused for having no draft; library_classes.rs throws one away from a model with problems.
        ("discard_library_draft", json!({ "path": path, "library": "sorting" }), NotForProblems, false),
        ("delete_model", json!({ "path": "copy.json" }), Works, false),
    ];
    // Every operation that takes a model file's path is in the table.
    let mut taking: Vec<&str> = Catalogue::all_operations()
        .into_iter()
        .filter(|operation| {
            let properties = operation.input_schema["properties"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            ["path", "model"]
                .iter()
                .any(|key| properties.contains_key(*key))
                || (properties.contains_key("from")
                    && properties.contains_key("to")
                    && operation.name != "get_decisions")
        })
        .map(|operation| operation.name)
        .collect();
    taking.sort_unstable();
    let mut tabled: Vec<&str> = table.iter().map(|(name, ..)| *name).collect();
    tabled.sort_unstable();
    tabled.dedup();
    assert_eq!(
        tabled, taking,
        "an operation taking a model's path chooses its row here"
    );

    for (name, input, row, as_agent) in table {
        let catalogue = if as_agent { &agent } else { &setup.catalogue };
        let result = catalogue.call(name, input.clone());
        match (row, result) {
            (Works, Ok(output)) => assert_fits_its_schema(catalogue, name, &output),
            (NotForProblems, Ok(_)) => {}
            (NotForProblems, Err(error)) => assert!(
                error.problems.is_empty() && !error.message.contains("problem"),
                "{name} {input}: {error}"
            ),
            (Refuses, Err(error)) => assert!(!error.problems.is_empty(), "{name} {input}: {error}"),
            (row, result) => panic!(
                "{name} {input}: expected {row:?}, got {:?}",
                result.map_err(|error| error.to_json())
            ),
        }
    }
}
