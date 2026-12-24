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

/// The attribute of the user's own `name` as get_attributes gives `target`.
fn own(both: &Both, target: Value, name: &str) -> Value {
    let got = both.user.call("get_attributes", json!({ "path": "line.json", "target": target })).unwrap();
    got["own"].as_array().unwrap_or_else(|| panic!("{got}")).iter().find(|own| own["attribute"] == name).unwrap_or_else(|| panic!("{name} not in {got}")).clone()
}

/// `line()` with an enum of the user's own, an attribute of every kind of type, a class derived
/// from Press and an MU class with an attribute.
fn richer() -> Value {
    let mut model = line();
    model["enums"] = json!({ "Colour": ["red", "blue"] });
    let declared = model["classes"][0]["attributes"]["own_attributes"].as_object_mut().unwrap();
    for (name, attribute) in [
        ("paint", json!({ "type": "Colour" })),
        ("note", json!({ "type": "String" })),
        ("due", json!({ "type": "Time", "default": "1:00" })),
        ("ready", json!({ "type": "Bool" })),
        ("strokes", json!({ "type": "Int", "default": 3 })),
        ("reach", json!({ "type": "Length" })),
    ] {
        declared.insert(name.to_string(), attribute);
    }
    model["classes"].as_array_mut().unwrap().push(json!({ "name": "Big press", "parent": "Press", "attributes": { "wear": "20%" } }));
    model["classes"].as_array_mut().unwrap().push(json!({ "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "weight": { "type": "Float", "default": 2.5 } } } }));
    model["instances"][0]["attributes"]["mu_class"] = json!("Part");
    model
}

#[test]
fn get_attributes_gives_each_attribute_of_the_users_own_with_its_type_value_and_source() {
    let both = Both::new("own-read", &richer());
    let press = |name: &str| json!({ "instance": name });
    assert_eq!(own(&both, press("Press 1"), "spare"), json!({ "attribute": "spare", "type": "Object<Press>", "value": "Press 2", "from": "instance", "declared_by": "Press" }));
    assert_eq!(own(&both, press("Press 1"), "wear"), json!({ "attribute": "wear", "type": "Share", "value": "5%", "from": "class", "class": "Press", "declared_by": "Press" }));
    assert_eq!(own(&both, press("Press 2"), "spare"), json!({ "attribute": "spare", "type": "Object<Press>", "value": "", "from": "built_in", "declared_by": "Press" }));
    assert_eq!(own(&both, press("Press 1"), "paint"), json!({ "attribute": "paint", "type": "Colour", "words": ["red", "blue"], "value": "red", "from": "built_in", "declared_by": "Press" }));
    assert_eq!(own(&both, press("Press 1"), "due")["value"], "00:01:00");
    // A class's own value, over what the class declaring it gives, and an MU class's attribute.
    assert_eq!(own(&both, json!({ "class": "Big press" }), "wear"), json!({ "attribute": "wear", "type": "Share", "value": "20%", "from": "class", "class": "Big press", "declared_by": "Press" }));
    assert_eq!(own(&both, json!({ "class": "Part" }), "weight")["value"], 2.5);
    // The declarations as one value are a class's alone, and only with `all`.
    for (target, all, listed) in [(press("Press 1"), true, false), (json!({ "class": "Press" }), false, false), (json!({ "class": "Press" }), true, true)] {
        let got = both.user.call("get_attributes", json!({ "path": "line.json", "target": target, "all": all })).unwrap();
        assert_eq!(got["attributes"].as_array().unwrap().iter().any(|value| value["attribute"] == "own_attributes"), listed, "{target} {all}");
    }
    // Nothing is said of what has none.
    let got = both.user.call("get_attributes", json!({ "path": "line.json", "target": press("Out") })).unwrap();
    assert!(got.get("own").is_none(), "{got}");
}

#[test]
fn a_value_of_the_wrong_type_for_an_attribute_of_the_users_own_is_refused_and_nothing_is_saved() {
    let both = Both::new("own-wrong", &richer());
    let before = both.folder.read("line.json");
    let refused = |operation: &str, input: Value| {
        let mut input = input;
        input["path"] = json!("line.json");
        let refused = both.agent.call(operation, input.clone()).err().unwrap_or_else(|| panic!("{operation} {input} was taken"));
        assert_eq!(serde_json::to_value(&refused).unwrap()["kind"], "invalid_input", "{operation}: {refused}");
        assert!(refused.message.contains("of the wrong type, which crabsim never saves") && refused.message.contains("`types`"), "{operation}: {refused}");
        assert_eq!(both.folder.read("line.json"), before, "{operation} saved something");
        refused
    };
    for (attribute, value) in
        [("wear", json!(true)), ("wear", json!("5 m")), ("spare", json!(3)), ("paint", json!("green")), ("note", json!(7)), ("due", json!("soon")), ("ready", json!("yes")), ("strokes", json!(1.5)), ("reach", json!("2 m/s")), ("reach", json!([1]))]
    {
        let error = refused("set_instance_values", json!({ "values": [{ "name": "Press 1", "attribute": attribute, "value": value }] }));
        assert_eq!((error.problems[0].pointer.as_str(), error.problems[0].name.as_deref()), (format!("/instances/1/attributes/{attribute}").as_str(), Some("Press 1")), "{error}");
        assert!(error.problems[0].change.is_some(), "{error}");
        refused("set_class_values", json!({ "values": [{ "name": "Big press", "attribute": attribute, "value": value }] }));
    }
    refused("add_instances", json!({ "instances": [{ "name": "Press 3", "class": "Press", "attributes": { "wear": "much" }, "position": { "x": 0, "y": 0 } }] }));
    refused("run_commands", json!({ "commands": "set Press 1.ready soon" }));
    let mut whole: Value = serde_json::from_str(&before).unwrap();
    whole["instances"][2]["attributes"] = json!({ "wear": "much" });
    refused("write_model", json!({ "text": whole.to_string(), "overwrite": true }));
    // Another type for an attribute makes the values given it wrong ones, unless they go along.
    let mut declared = whole["classes"][0]["attributes"]["own_attributes"].clone();
    declared["spare"] = json!({ "type": "Bool" });
    refused("set_class_values", json!({ "values": [{ "name": "Press", "attribute": "own_attributes", "value": declared }] }));
}

#[test]
fn a_value_of_the_right_type_that_doesnt_fit_yet_is_saved_and_a_wrong_one_already_there_stays_open_to_mending() {
    let mut model = richer();
    model["instances"][2]["attributes"] = json!({ "wear": "much", "strokes": 1.5 });
    let both = Both::new("own-mending", &model);
    let set = |name: &str, attribute: &str, value: Value| both.agent.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] }));
    assert_eq!(set("Press 2", "spare", json!("Press 9")).unwrap()["valid"], false, "an object that isn't there yet");
    set("Press 2", "strokes", json!(2)).expect("one wrong value mended, the other still there");
    set("Press 2", "wear", json!("lots")).expect_err("another wrong value in its place");
    set("Press 2", "wear", Value::Null).unwrap();
    assert_eq!(set("Press 2", "spare", json!("Press 1")).unwrap()["valid"], true);
}

#[test]
fn a_command_sets_and_restores_an_attribute_of_the_users_own_as_its_type_is_typed() {
    let both = Both::new("own-commands", &richer());
    let run = |commands: &str| both.agent.call("run_commands", json!({ "path": "line.json", "commands": commands }));
    let press = |place: usize| serde_json::from_str::<Value>(&both.folder.read("line.json")).unwrap()["instances"][place]["attributes"].clone();
    let done = run("set Press 2.wear 15%; set Press 2.spare press 1; set Press 2.paint BLUE; set Press 2.note 7; set Press 2.due 90s; set Press 2.ready true; set Press 2.strokes 12; set Press 2.reach 600 mm").unwrap();
    assert_eq!(done["valid"], true, "{done}");
    assert_eq!(press(2), json!({ "wear": "15%", "spare": "Press 1", "paint": "blue", "note": "7", "due": "00:01:30", "ready": true, "strokes": 12, "reach": 0.6 }));
    // By part of its name, on a class, and taken back.
    run("set Big press.strok 9; restore Press 2.wear; set Press 2.spare \"\"").unwrap();
    let model: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    assert_eq!(model["classes"][1]["attributes"]["strokes"], 9);
    assert!(press(2).get("wear").is_none(), "{}", press(2));
    // In the line that places the object, makes or renames its class, or declares the attribute.
    let done = run("add Press as Press 3; set Press 3.wear 30%; derive Big press as Huge press; set Huge press.wear 40%; class rename Huge press to Giant; set Giant.strokes 5; \
         set Station.own_attributes {\"crew\": {\"type\": \"Int\"}}; set Press 1.crew 2")
    .unwrap();
    assert_eq!(done["valid"], true, "{done}");
    assert_eq!((press(4)["wear"].clone(), press(1)["crew"].clone()), (json!("30%"), json!(2)));
    // One nobody declares is refused naming what there is.
    let refused = run("set Press 1.wearing 5%").unwrap_err();
    assert!(refused.message.contains("no attribute is called anything like `wearing`") && refused.message.contains("process_time") && refused.message.contains("strokes"), "{refused}");
    let refused = run("set Press 9.wear 5%").unwrap_err();
    assert!(refused.message.contains("no instance is called anything like `Press 9`"), "{refused}");
    // Only on what has it: a Drain has no `wear`.
    assert!(run("set Out.wear 5%").unwrap_err().message.contains("no attribute"), "Out isn't a Press");
}

#[test]
fn making_a_class_from_an_instance_takes_its_values_along() {
    let both = Both::new("own-make-class", &richer());
    both.agent.call("run_commands", json!({ "path": "line.json", "commands": "set Press 2.wear 50%" })).unwrap();
    both.agent.call("run_commands", json!({ "path": "line.json", "commands": "make class Worn press from Press 2; set Worn press.strokes 8" })).unwrap();
    let model: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    assert_eq!(model["classes"][3]["attributes"], json!({ "wear": "50%", "strokes": 8 }), "{model}");
    assert_eq!((&model["instances"][2]["class"], model["instances"][2].get("attributes")), (&json!("Worn press"), None), "{model}");
}

#[test]
fn the_command_line_completes_an_attribute_of_the_users_own_and_its_values() {
    let model = crabsim_model::load(&richer().to_string()).unwrap();
    let complete = |line: &str| crabsim_catalogue::commands::complete(line, &model, &[]);
    assert_eq!(complete("set Press 1.wea"), ["set Press 1.wear "]);
    assert_eq!(complete("restore Press 1.stro"), ["restore Press 1.strokes "]);
    assert!(complete("set Out.wea").is_empty());
    assert_eq!(complete("set Press 1.paint "), ["set Press 1.paint red", "set Press 1.paint blue"]);
    assert_eq!(complete("set Press 1.ready t"), ["set Press 1.ready true"]);
    assert_eq!(complete("set Press 1.spare press "), ["set Press 1.spare Press 1", "set Press 1.spare Press 2"]);
}

#[test]
fn query_model_finds_instances_by_an_attribute_of_the_users_own() {
    let both = Both::new("own-find", &richer());
    both.agent.call("run_commands", json!({ "path": "line.json", "commands": "set Press 2.wear 85%" })).unwrap();
    let find = |query: Value| {
        let mut query = query;
        query["kind"] = json!("find_instances");
        both.agent.call("query_model", json!({ "path": "line.json", "query": query }))
    };
    let names = |found: &Value| -> Vec<String> { found["instances"].as_array().unwrap().iter().map(|instance| instance["name"].as_str().unwrap().to_string()).collect() };
    let worn = find(json!({ "conditions": [{ "attribute": "wear", "op": ">", "value": "80%" }] })).unwrap();
    assert_eq!((names(&worn), &worn["instances"][0]["values"]), (vec!["Press 2".to_string()], &json!({ "wear": "85%" })), "{worn}");
    assert_eq!(names(&find(json!({ "conditions": [{ "attribute": "due", "op": "<=", "value": "60s" }, { "attribute": "paint", "op": "=", "value": "red" }] })).unwrap()), ["Press 1", "Press 2"]);
    assert_eq!(names(&find(json!({ "set_on_instance": "spare" })).unwrap()), ["Press 1"]);
    for (condition, why) in [(json!({ "attribute": "spare", "op": ">", "value": "Press 1" }), "only be compared with ="), (json!({ "attribute": "wear", "op": "=", "value": "5 m" }), "of type Share"), (json!({ "attribute": "tear", "op": "=", "value": 1 }), "there is no attribute `tear`")] {
        let refused = find(json!({ "conditions": [condition] })).unwrap_err();
        assert!(refused.message.contains(why), "{refused}");
    }
}

#[test]
fn a_sweep_runs_an_attribute_of_the_users_own_over_its_values() {
    let mut model = line();
    model["instances"][1]["attributes"]["process_time"] = json!({ "rules": ["when this.wear >= 50% then 8s"], "default": "4" });
    let both = Both::new("own-sweep", &model);
    let started = both.user.call("start_run", json!({ "model": "line.json", "length": "1h", "deterministic": true, "sweep": ["Press 1.wear 10%, 60%"] })).unwrap();
    both.user.wait_for_runs();
    let busy = |run: &Value| {
        let results = both.user.call("query_results", json!({ "sql": format!("SELECT value FROM statistics WHERE run = '{}' AND object = 'Press 1' AND statistic = 'working_share'", run.as_str().unwrap()) })).unwrap();
        results["rows"][0][0].as_f64().unwrap_or_else(|| panic!("{results}"))
    };
    let variants = started["variants"].as_array().unwrap();
    assert_eq!(variants[1]["label"], "Press 1.wear 60%");
    let (fresh, worn) = (busy(&variants[0]["run"]), busy(&variants[1]["run"]));
    assert!((fresh - 0.4).abs() < 0.01 && (worn - 0.8).abs() < 0.01, "{fresh} {worn}");
}
