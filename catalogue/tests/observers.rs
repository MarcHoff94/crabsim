//! Observers as rows for agents (ADR 0038 amended, spec issue 338, PR 3), through `call(name,
//! JSON)` as an agent calls it: `edit_model` and the command line changing one row, read-only
//! attributes refused, `get_attributes` giving every row with where it comes from, and `get_code`
//! saying which `Change<T>` a function observes.

mod common;

use common::Setup;
use serde_json::{json, Value};

/// The routing example's model, its stations of class `Line`, which observes `idle` and `busy`
/// with `routing.watch` (a `Change<Bool>`), with its module in `code/`.
fn with_rows(name: &str) -> Setup {
    let setup = Setup::new(name);
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut model: Value = serde_json::from_str(&std::fs::read_to_string(repository.join("code-examples/routing/every-nth.json")).unwrap()).unwrap();
    model["classes"] = json!([{ "name": "Line", "parent": "Station", "attributes": { "on_change": {
        "idle": { "function": "routing.watch" },
        "busy": { "function": "routing.watch" }
    } } }]);
    for instance in model["instances"].as_array_mut().unwrap() {
        if instance["name"] == "Left" || instance["name"] == "Right" {
            instance["class"] = json!("Line");
        }
    }
    std::fs::create_dir_all(setup.folder.join("code")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/routing.wasm")).unwrap();
    setup.folder.write("line.json", &model.to_string());
    setup.ok("adopt_model", json!({ "path": "line.json" }));
    setup
}

fn edit(setup: &Setup, changes: Value) -> Value {
    setup.ok("edit_model", json!({ "path": "line.json", "changes": changes }))
}

fn refused(setup: &Setup, changes: Value) -> String {
    // The message, with every problem and the change that made it.
    setup.err("edit_model", json!({ "path": "line.json", "changes": changes })).to_string()
}

/// Each row that applies as `(attribute, applies, class)`.
fn rows(setup: &Setup, target: Value) -> Vec<(String, String, String)> {
    let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": target }));
    got["on_change"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row["attribute"].as_str().unwrap().to_string(), row["applies"].as_str().unwrap().to_string(), row["class"].as_str().unwrap_or_default().to_string()))
        .collect()
}

fn own(setup: &Setup, instance: &str) -> Value {
    let model: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
    model["instances"].as_array().unwrap().iter().find(|found| found["name"] == instance).unwrap()["attributes"]["on_change"].clone()
}

fn row(attribute: &str, applies: &str, class: &str) -> (String, String, String) {
    (attribute.to_string(), applies.to_string(), class.to_string())
}

#[test]
fn edit_model_changes_one_row_and_restores_it() {
    let setup = with_rows("observer-rows-edit");
    let left = json!({ "instance": "Left" });
    let right = json!({ "instance": "Right" });
    assert_eq!(rows(&setup, left.clone()), vec![row("idle", "inherited", "Line"), row("busy", "inherited", "Line")]);

    // A row of its own in place of the class's, one switched off, one added, each alone.
    edit(&setup, json!([
        { "change": "set_attribute", "target": left, "attribute": "on_change.busy", "value": { "function": "routing.watch", "with": {} } },
        { "change": "set_attribute", "target": left, "attribute": "on_change.blocked", "value": { "function": "routing.watch" } },
        { "change": "set_attribute", "target": right, "attribute": "on_change.idle", "value": "off" }
    ]));
    assert_eq!(rows(&setup, left.clone()), vec![row("idle", "inherited", "Line"), row("busy", "replaces", "Line"), row("blocked", "own", "")]);
    assert_eq!(rows(&setup, right.clone()), vec![row("idle", "off", "Line"), row("busy", "inherited", "Line")]);
    assert_eq!(own(&setup, "Right"), json!({ "idle": "off" }));
    let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": right }));
    assert_eq!(got["on_change"][0]["value"], "off", "{got}");
    assert!(got["attributes"].as_array().unwrap().iter().all(|attribute| attribute["attribute"] != "on_change"), "the rows say it: {got}");

    // Setting a row again keeps its place; restoring takes one row back, and the last takes the table.
    edit(&setup, json!([{ "change": "set_attribute", "target": left, "attribute": "on_change.busy", "value": "off" }]));
    assert_eq!(own(&setup, "Left").as_object().unwrap().keys().collect::<Vec<_>>(), vec!["busy", "blocked"]);
    edit(&setup, json!([{ "change": "restore_inheritance", "target": left, "attribute": "on_change.busy" }]));
    assert_eq!(rows(&setup, left.clone()), vec![row("idle", "inherited", "Line"), row("busy", "inherited", "Line"), row("blocked", "own", "")]);
    edit(&setup, json!([{ "change": "restore_inheritance", "target": right, "attribute": "on_change.idle" }]));
    assert_eq!(own(&setup, "Right"), Value::Null, "an empty table goes");
    let message = refused(&setup, json!([{ "change": "restore_inheritance", "target": right, "attribute": "on_change.busy" }]));
    assert!(message.contains("no row of its own on `busy`"), "{message}");

    // `on_change` as a whole still takes every own row back; the class's rows apply again.
    edit(&setup, json!([{ "change": "restore_inheritance", "target": left, "attribute": "on_change" }]));
    assert_eq!(rows(&setup, left), vec![row("idle", "inherited", "Line"), row("busy", "inherited", "Line")]);

    // A class's row added later reaches its instances; the history words a row as the line does.
    edit(&setup, json!([{ "change": "set_attribute", "target": { "class": "Line" }, "attribute": "on_change.failed", "value": { "function": "routing.watch" } }]));
    assert_eq!(rows(&setup, right).last(), Some(&row("failed", "inherited", "Line")));
    let history = setup.ok("get_history", json!({ "path": "line.json" }));
    assert_eq!(history["entries"][0]["what"], "set Line.on_change.failed routing.watch", "{history}");
}

#[test]
fn a_row_the_model_refuses_names_the_change_that_made_it() {
    let setup = with_rows("observer-rows-refused");
    let left = json!({ "instance": "Left" });
    // Off where no class observes, and an attribute a Station can't observe.
    let message = refused(&setup, json!([{ "change": "set_attribute", "target": left, "attribute": "on_change.blocked", "value": "off" }]));
    assert!(message.contains("on_change/blocked"), "{message}");
    let message = refused(&setup, json!([{ "change": "set_attribute", "target": left, "attribute": "on_change.capacity", "value": { "function": "routing.watch" } }]));
    assert!(message.contains("can't change during a run yet"), "{message}");
    let message = refused(&setup, json!([{ "change": "set_attribute", "target": left, "attribute": "on_change.", "value": "off" }]));
    assert!(message.contains("names no row"), "{message}");
}

#[test]
fn read_only_attributes_are_refused_saying_they_can_be_observed() {
    let setup = with_rows("observer-read-only");
    for attribute in ["failed", "state", "mus"] {
        let message = refused(&setup, json!([{ "change": "set_attribute", "target": { "instance": "Left" }, "attribute": attribute, "value": true }]));
        assert!(message.contains(&format!("`{attribute}` is read-only")) && message.contains("on_change"), "{message}");
    }
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "set Left.failed true" }));
    assert!(refused["message"].as_str().unwrap().contains("`failed` is read-only"), "{refused}");
}

#[test]
fn the_command_line_sets_and_restores_a_row_matching_its_attribute_by_part_of_its_name() {
    let setup = with_rows("observer-rows-line");
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Left.on_change.fail routing.watch; set Right.on_change.idle off; set Line.on_change.block routing.watch {\"x\": 1}" }));
    assert_eq!(own(&setup, "Left"), json!({ "failed": { "function": "routing.watch" } }));
    assert_eq!(own(&setup, "Right"), json!({ "idle": "off" }));
    let model: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
    assert_eq!(model["classes"][0]["attributes"]["on_change"]["blocked"], json!({ "function": "routing.watch", "with": { "x": 1 } }));

    setup.ok("run_commands", json!({ "path": "line.json", "commands": "restore Left.on_change.failed; restore Right.on_change.idle" }));
    assert_eq!((own(&setup, "Left"), own(&setup, "Right")), (Value::Null, Value::Null));

    let unclear = setup.err("run_commands", json!({ "path": "line.json", "commands": "set Left.on_change.ing routing.watch" }));
    assert!(unclear["message"].as_str().unwrap().contains("could be"), "{unclear}");
    let no_function = setup.err("run_commands", json!({ "path": "line.json", "commands": "set Left.on_change.idle watch" }));
    assert!(no_function["message"].as_str().unwrap().contains("<module>.<function>"), "{no_function}");
}

#[test]
fn get_code_says_which_change_a_function_observes() {
    let setup = with_rows("observer-get-code");
    let code = setup.ok("get_code", json!({ "module": "routing" }));
    let functions = code["modules"][0]["functions"].as_array().unwrap();
    let watch = functions.iter().find(|function| function["function"] == "routing.watch").unwrap();
    assert_eq!(watch["observes"], "Change<Bool>", "{watch}");
    assert!(watch["parameters"].as_array().unwrap().contains(&json!("change: Change<Bool>")), "{watch}");
    let every_nth = functions.iter().find(|function| function["function"] == "routing.every_nth").unwrap();
    assert!(every_nth.get("observes").is_none(), "{every_nth}");
}
