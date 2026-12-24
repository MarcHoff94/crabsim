//! Attributes of the user's own on objects (ADR 0044, spec issue 403 T6) through the operations: a
//! rename reaches every type, value and line naming what it renames, for an agent too where an
//! agreed line names it, and a stored run words what it found.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

/// In -> Press 1 -> Press 2 -> Out, a Press naming the one that stands in for it, in a value, a
/// rule and an agreed line.
fn line() -> Value {
    json!({
        "format_version": 5,
        "classes": [
            { "name": "Press", "parent": "Station", "attributes": { "process_time": "4", "own_attributes": {
                "spare": { "type": "Object<Press>" }, "wear": { "type": "Share", "default": "5%" }
            } } }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Press 1", "class": "Press", "attributes": { "spare": "Press 2", "process_time": { "rules": ["when this.spare = Press 2 then 5s"], "default": "4" } } },
            { "name": "Press 2", "class": "Press" },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press 1", "exit": 1, "entrance": 1 },
            { "from": "Press 1", "to": "Press 2", "exit": 1, "entrance": 1 },
            { "from": "Press 2", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "scenarios": [{ "name": "Normal", "length": "1h" }],
        "expectations": [
            { "id": "spare", "text": "Press 1.spare now = Press 2", "scenarios": ["Normal"] },
            { "id": "worn", "text": "every Press.wear now <= 80%", "scenarios": ["Normal"] }
        ]
    })
}

struct Both {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Both {
    fn new(name: &str, model: &Value) -> Both {
        let folder = TempFolder::new(name);
        folder.write("line.json", &model.to_string());
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("adopt_model", json!({ "path": "line.json" })).unwrap();
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.call("claim_model", json!({ "path": "line.json", "goal": "clearer names", "doing": "renaming" })).unwrap();
        agent.call("read_model", json!({ "path": "line.json" })).unwrap();
        Both { folder, user, agent }
    }

    /// Renames as the agent, giving the file afterwards.
    fn rename(&self, operation: &str, from: &str, to: &str) -> (Value, Value) {
        let renamed = self.agent.call(operation, json!({ "path": "line.json", "name": from, "to": to })).unwrap_or_else(|error| panic!("{operation}: {error}"));
        (renamed, serde_json::from_str(&self.folder.read("line.json")).unwrap())
    }
}

#[test]
fn an_agents_rename_in_a_valid_model_reaches_own_attributes_and_the_lines_reading_them() {
    let both = Both::new("own-renames", &line());
    let (renamed, model) = both.rename("rename_instance", "Press 2", "Press B");
    assert_eq!(renamed["valid"], true, "{renamed}");
    assert_eq!(model["instances"][1]["attributes"]["spare"], "Press B");
    assert_eq!(model["instances"][1]["attributes"]["process_time"]["rules"], json!(["when this.spare = Press B then 5s"]));
    assert_eq!(model["expectations"][0]["text"], "Press 1.spare now = Press B");
    let (renamed, model) = both.rename("rename_class", "Press", "Tools/Press");
    assert_eq!(renamed["valid"], true, "{renamed}");
    assert_eq!(model["classes"][0]["attributes"]["own_attributes"]["spare"]["type"], "Object<Tools/Press>");
    assert_eq!(model["expectations"][1]["text"], "every Tools/Press.wear now <= 80%");
}

#[test]
fn an_agents_rename_in_a_file_with_problems_is_no_change_of_the_agreed_line() {
    let mut model = line();
    model["instances"][2]["attributes"] = json!({ "wear": "140%", "detour": "Nowhere" });
    let both = Both::new("own-renames-problems", &model);
    let (_, model) = both.rename("rename_instance", "Press 2", "Press B");
    assert_eq!(model["expectations"][0]["text"], "Press 1.spare now = Press B");
    assert_eq!(model["instances"][1]["attributes"]["spare"], "Press B");
}

#[test]
fn an_agent_cant_give_an_agreed_line_another_object() {
    let both = Both::new("own-agreed", &line());
    let mut model: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    model["expectations"][0]["text"] = json!("Press 1.spare now = Press 1");
    let refused = both.agent.call("write_model", json!({ "path": "line.json", "text": model.to_string(), "overwrite": true })).unwrap_err();
    assert!(refused.message.contains("changes the agreed expectation `spare`"), "{refused}");
}

#[test]
fn a_renamed_instance_is_renamed_in_an_attribute_a_librarys_class_declares() {
    let (folder, home) = (TempFolder::new("own-library"), TempFolder::new("own-library-home"));
    let library = json!({ "format_version": 2, "name": "tools", "version": 1, "classes": [
        { "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "spare": { "type": "Object<Press>" } } } }
    ] });
    home.write("libraries/tools/v1/library.json", &library.to_string());
    let mut settings = Settings::new(&folder.path, Source::Cli);
    settings.home = Some(home.path.clone());
    let user = Catalogue::open(settings).unwrap();
    let mut model = line();
    model["libraries"] = json!({ "tools": 1 });
    model.as_object_mut().unwrap().remove("classes");
    model["expectations"].as_array_mut().unwrap().pop();
    for press in [1, 2] {
        model["instances"][press]["class"] = json!("tools/Press");
    }
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    let renamed = user.call("rename_instance", json!({ "path": "line.json", "name": "Press 2", "to": "Press B" })).unwrap();
    assert_eq!(renamed["valid"], true, "{renamed}");
    let model: Value = serde_json::from_str(&folder.read("line.json")).unwrap();
    assert_eq!(model["instances"][1]["attributes"]["spare"], "Press B");
    assert_eq!(model["expectations"][0]["text"], "Press 1.spare now = Press B");
}

#[test]
fn a_checks_results_name_the_attribute_and_give_no_mean_of_a_word() {
    let both = Both::new("own-results", &line());
    let started = both.user.call("run_scenarios", json!({ "path": "line.json" })).unwrap();
    both.user.wait_for_runs();
    let run = started["runs"][0]["run"].as_str().unwrap_or_else(|| panic!("{started}"));
    let results = both.user.call("run_results", json!({ "run": run })).unwrap();
    let lines = results["expectations"].as_array().unwrap_or_else(|| panic!("{results}"));
    assert_eq!((&lines[0]["figure"], &lines[0]["verdict"], &lines[0]["mean"]), (&json!("spare"), &json!("met"), &Value::Null), "{lines:?}");
    assert_eq!((&lines[1]["figure"], &lines[1]["verdict"], &lines[1]["met"]), (&json!("wear"), &json!("met"), &json!("2 of 2")), "{lines:?}");
}
