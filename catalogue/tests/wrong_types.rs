//! Values of the wrong type (ADR 0044, spec issue 403, PR T3): every built-in attribute given
//! values of every other type is refused by each operation that changes a model, with nothing
//! saved, each problem naming what made it and how such a value is written; one of the right type
//! that doesn't fit yet is saved as a problem; and a file changed outside crabsim opens with its
//! wrong values and can be mended one by one.

mod common;

use common::{Setup, TempFolder};
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::{Attribute, Changeable, Model, BUILT_IN_CLASSES, BUILT_IN_MU_CLASS};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// One value of every type, and of everything that is no single value.
fn a_value_of_each() -> Vec<Value> {
    vec![
        json!(3),
        json!(1.5),
        json!(true),
        json!("hello there"),
        json!("300s"),
        json!("0.6 m"),
        json!("0.5 m/s"),
        json!("90°"),
        json!("97%"),
        json!("unlimited"),
        json!("routing.every_nth"),
        json!(["hello"]),
        json!([{ "straight": "0.5 m/s" }]),
        json!([{ "at": 3, "process_time": 20 }]),
        json!({ "x": 1.5, "y": "2" }),
        json!({ "length": "2 m/s" }),
        json!({ "left": [1], "blocked": 4 }),
        json!({ "rules": [3], "default": 20 }),
        json!({ "code": { "function": "nowhere" } }),
        json!({ "colour": { "type": 3 } }),
        json!({ "availability": "1 m", "repair_time": { "constant": 5 } }),
    ]
}

/// Each attribute on a built-in class for each type it has, with the values of a wrong type for it.
fn wrong_for_each() -> Vec<(&'static str, Attribute, Vec<Value>)> {
    let (mut cases, mut tried) = (Vec::new(), BTreeSet::new());
    for built_in in BUILT_IN_CLASSES {
        for attribute in Attribute::ALL.into_iter().filter(|attribute| attribute.applies_to(built_in)) {
            if tried.insert((attribute.name(), attribute.value_type(built_in).written.to_string())) {
                let wrong: Vec<Value> = a_value_of_each().into_iter().filter(|value| !Model::default().wrong_types(attribute, built_in, value).is_empty()).collect();
                assert!(wrong.len() > 5, "{built_in}.{}: {wrong:?}", attribute.name());
                cases.push((built_in, attribute, wrong));
            }
        }
    }
    let names: BTreeSet<&str> = cases.iter().map(|(_, attribute, _)| attribute.name()).collect();
    assert_eq!(names.len(), Attribute::ALL.len(), "every attribute is tried");
    cases
}

/// Panics unless `refused` is a refusal of values of the wrong type naming every one of `names`,
/// each with the item that gave it when the call has several.
fn assert_wrong(refused: &Value, names: &[String], what: &str) {
    assert_eq!(refused["kind"], "invalid_input", "{what}: {refused}");
    assert!(refused["message"].as_str().unwrap().contains("of the wrong type, which crabsim never saves. Nothing was changed"), "{what}: {refused}");
    let named: BTreeSet<&str> = refused["problems"].as_array().unwrap().iter().map(|problem| problem["name"].as_str().unwrap()).collect();
    assert_eq!(named, names.iter().map(String::as_str).collect(), "{what}: {refused}");
}

/// An empty model at `line.json`, or one with an instance or a class of `built_in` for each of
/// `count` values: `V0`, `V1` and so on.
fn model_of(built_in: &str, count: usize) -> String {
    let named = |key: &str| -> Vec<Value> { (0..count).map(|at| json!({ "name": format!("V{at}"), key: built_in })).collect() };
    let (classes, instances) = if built_in == BUILT_IN_MU_CLASS { (named("parent"), Vec::new()) } else { (Vec::new(), named("class")) };
    json!({ "format_version": 5, "classes": classes, "instances": instances, "connections": [] }).to_string()
}

#[test]
fn every_attribute_given_a_value_of_a_wrong_type_is_refused_by_every_operation_and_nothing_is_saved() {
    let setup = Setup::new("wrong-types-every");
    for (built_in, attribute, wrong) in wrong_for_each() {
        let name = attribute.name();
        let names: Vec<String> = (0..wrong.len()).map(|at| format!("V{at}")).collect();
        let is_mu = built_in == BUILT_IN_MU_CLASS;
        let each = |key: &str, extra: Value| -> Vec<Value> {
            let item = |at: usize, value: &Value| {
                let mut item = json!({ "name": format!("V{at}"), key: built_in });
                item["attributes"] = json!({ name: value });
                extra.as_object().into_iter().flatten().for_each(|(field, value)| item[field.as_str()] = value.clone());
                item
            };
            wrong.iter().enumerate().map(|(at, value)| item(at, value)).collect()
        };
        let refused = |operation: &str, input: Value| {
            let before = setup.folder.read("line.json");
            let refused = setup.err(operation, input);
            assert_wrong(&refused, &names, &format!("{operation} {built_in}.{name}"));
            assert_eq!(setup.folder.read("line.json"), before, "{operation} {built_in}.{name} saved something");
            for problem in refused["problems"].as_array().unwrap() {
                assert!(problem["pointer"].as_str().unwrap().contains(&format!("/attributes/{name}")), "{operation}: {problem}");
                if operation != "write_model" {
                    assert!(problem["change"].as_str().unwrap().contains(problem["name"].as_str().unwrap()), "{operation}: {problem}");
                }
            }
        };

        setup.ok("write_model", json!({ "path": "line.json", "text": model_of(built_in, 0), "overwrite": true }));
        refused("add_classes", json!({ "path": "line.json", "classes": each("parent", Value::Null) }));
        if !is_mu {
            refused("add_instances", json!({ "path": "line.json", "instances": each("class", json!({ "position": { "x": 0, "y": 0 } })) }));
        }
        let (key, list) = if is_mu { ("parent", "classes") } else { ("class", "instances") };
        let mut text = json!({ "format_version": 5, "classes": [], "instances": [], "connections": [] });
        text[list] = json!(each(key, Value::Null));
        refused("write_model", json!({ "path": "line.json", "text": text.to_string(), "overwrite": true }));

        setup.ok("write_model", json!({ "path": "line.json", "text": model_of(built_in, wrong.len()), "overwrite": true }));
        let values: Vec<Value> = wrong.iter().enumerate().map(|(at, value)| json!({ "name": format!("V{at}"), "attribute": name, "value": value })).collect();
        refused(if is_mu { "set_class_values" } else { "set_instance_values" }, json!({ "path": "line.json", "values": values }));
        // The command language reads what is typed its own way: what it makes of it is refused, or
        // of the right type.
        for (at, value) in wrong.iter().enumerate() {
            let typed = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
            let before = setup.folder.read("line.json");
            if setup.catalogue.call("run_commands", json!({ "path": "line.json", "commands": format!("set V{at}.{name} {typed}") })).is_err() {
                assert_eq!(setup.folder.read("line.json"), before);
            }
        }
        let saved: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
        for owner in saved[list].as_array().unwrap() {
            if let Some(value) = owner.pointer(&format!("/attributes/{name}")) {
                assert_eq!(Model::default().wrong_types(attribute, built_in, value), [], "run_commands saved {built_in}.{name} {value}");
            }
        }
    }
}

const LINE: &str = r#"{"format_version":5,"enums":{"Colour":["red","blue"]},"classes":[
  {"name":"Part","parent":"MU","attributes":{"own_attributes":{"colour":{"type":"Colour"},"order":{"type":"Int"}}}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10","mu_class":"Part","mu_values":{"colour":"blue"}}},
  {"name":"Work","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":{"rules":["when mu.colour = blue then 30s","otherwise default"],"default":"20s"}}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}],
  "scenarios":[{"name":"Base"}]}"#;

fn line(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup
}

fn saved(setup: &Setup) -> Value {
    serde_json::from_str(&setup.folder.read("line.json")).unwrap()
}

#[test]
fn a_scenarios_changed_value_of_a_wrong_type_is_refused_in_the_model_and_in_a_request() {
    let setup = line("wrong-types-scenarios");
    let agent = Catalogue::open(Settings::new(&setup.folder.path, Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a check", "doing": "proposing" })).unwrap();
    let before = setup.folder.read("line.json");
    for changeable in Changeable::ALL {
        for value in a_value_of_each().into_iter().filter(|value| changeable.wrong_type(value).is_some()) {
            let scenario = json!({ "name": "Slow", "changes": [{ "all": true, "attribute": changeable.name(), "value": value }] });
            let what = format!("{} {value}", changeable.name());
            agent.call("add_request", json!({ "path": "line.json", "reason": "why not", "scenarios": [scenario] })).expect_err(&what);
            let mut text: Value = serde_json::from_str(LINE).unwrap();
            text["scenarios"] = json!([scenario]);
            let refused = agent.call("write_model", json!({ "path": "line.json", "text": text.to_string(), "overwrite": true })).expect_err(&what);
            assert_eq!(refused.problems[0].pointer, "/scenarios/0/changes/0/value", "{what}: {refused}");
        }
    }
    assert_eq!(setup.folder.read("line.json"), before);
    // One of the user's own takes what its class declares.
    let mut own: Value = serde_json::from_str(LINE).unwrap();
    own["classes"].as_array_mut().unwrap().push(json!({ "name": "Worn", "parent": "Station", "attributes": { "own_attributes": { "tool_wear": { "type": "Share", "default": "0%" } } } }));
    own["instances"].as_array_mut().unwrap().push(json!({ "name": "Worn 1", "class": "Worn" }));
    agent.call("write_model", json!({ "path": "line.json", "text": own.to_string(), "overwrite": true })).unwrap();
    let tool_wear = |value: &Value| json!([{ "name": "Worn", "changes": [{ "classes": ["Worn"], "attribute": "tool_wear", "value": value }] }]);
    for value in [json!("soon"), json!(true), json!([1])] {
        let refused = agent.call("add_request", json!({ "path": "line.json", "reason": "why not", "scenarios": tool_wear(&value) })).expect_err(&value.to_string());
        assert!(refused.message.contains("[1]") || refused.problems[0].message.contains("not a Share"), "{value}: {refused:?}");
        own["scenarios"] = tool_wear(&value);
        let refused = agent.call("write_model", json!({ "path": "line.json", "text": own.to_string(), "overwrite": true })).expect_err(&value.to_string());
        assert_eq!(refused.problems[0].pointer, "/scenarios/0/changes/0/value", "{value}: {refused}");
    }
    agent.call("add_request", json!({ "path": "line.json", "reason": "worn", "scenarios": tool_wear(&json!("15%")) })).unwrap();
    // Another type for it leaves the value as a problem of the scenario, which only the user changes.
    own["scenarios"] = tool_wear(&json!("15%"));
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    setup.ok("write_model", json!({ "path": "line.json", "text": own.to_string(), "overwrite": true }));
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a check", "doing": "retyping" })).unwrap();
    let retyped = agent.call("set_class_values", json!({ "path": "line.json", "values": [{ "name": "Worn", "attribute": "own_attributes", "value": { "tool_wear": { "type": "Bool", "default": false } } }] })).unwrap();
    assert_eq!(retyped["valid"], true, "{retyped:#}");
    let checked = setup.ok("validate_model", json!({ "path": "line.json" }));
    assert_eq!(checked["scenario_problems"][0]["pointer"], "/scenarios/0/changes/0/value", "{checked:#}");
    // Its own settings have types too.
    for (field, value) in [("length", json!("soon")), ("warm_up", json!(3)), ("observations", json!("many"))] {
        let mut text: Value = serde_json::from_str(LINE).unwrap();
        text["scenarios"] = json!([{ "name": "Base", field: value }]);
        let refused = agent.call("write_model", json!({ "path": "line.json", "text": text.to_string(), "overwrite": true })).expect_err(field);
        assert_eq!(refused.problems[0].pointer, format!("/scenarios/0/{field}"), "{refused}");
    }
}

#[test]
fn a_value_of_an_mu_attribute_has_the_type_its_class_declares() {
    let setup = line("wrong-types-mu");
    let set = |attribute: &str, value: Value| json!({ "path": "line.json", "values": [{ "name": "In", "attribute": attribute, "value": value }] });
    for (value, says) in [(json!({ "colour": "green" }), "\"green\" is not a Colour (red or blue)"), (json!({ "colour": 3 }), "3 is not a Colour (red or blue)"), (json!({ "order": "first" }), "\"first\" is not an Int")] {
        let refused = setup.err("set_instance_values", set("mu_values", value));
        assert!(refused["problems"][0]["message"].as_str().unwrap().starts_with(says), "{refused}");
        assert!(refused["message"].as_str().unwrap().contains("`types`"), "the kind syntax gives: {refused}");
    }
    // Another type leaves the values given of the old one wrong, unless the same call sets them.
    let declared = json!({ "colour": { "type": "Int" }, "order": { "type": "Int" } });
    let refused = setup.err("set_class_values", json!({ "path": "line.json", "values": [{ "name": "Part", "attribute": "own_attributes", "value": declared }] }));
    assert_eq!(refused["problems"][0]["pointer"], "/instances/0/attributes/mu_values/colour", "{refused}");
    setup.ok("run_commands", json!({ "path": "line.json", "commands": format!("set Part.own_attributes {declared}; set In.mu_values {{\"colour\": 3}}") }));
    assert_eq!(saved(&setup)["instances"][0]["attributes"]["mu_values"]["colour"], 3);
}

#[test]
fn a_value_of_the_right_type_that_does_not_fit_yet_is_saved_as_a_problem() {
    let setup = line("wrong-types-unfitting");
    for (name, attribute, value, mends) in [
        ("Work", "capacity", json!(0), json!(1)),
        ("Work", "detour", json!("Paint shop"), Value::Null),
        ("In", "mu_class", json!("Nobody"), json!("Part")),
        ("Work", "distribution", json!({ "rules": ["when class = Nobody then to Out"] }), Value::Null),
    ] {
        let set = |value: &Value| setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] }));
        let output = set(&value);
        assert_eq!(output["valid"], false, "{attribute} {value}: {output}");
        assert_eq!(saved(&setup).pointer(&format!("/instances/{}/attributes/{attribute}", if name == "In" { 0 } else { 1 })), Some(&value));
        assert_eq!(set(&mends)["valid"], true, "{attribute}");
    }
}

#[test]
fn a_file_changed_outside_opens_with_its_wrong_values_and_is_mended_one_by_one() {
    let setup = line("wrong-types-outside");
    let mut outside: Value = serde_json::from_str(LINE).unwrap();
    outside["instances"][1]["attributes"]["process_time"] = json!(true);
    outside["instances"][1]["attributes"]["capacity"] = json!("many");
    outside["instances"][0]["attributes"]["mu_values"]["colour"] = json!("green");
    setup.folder.write("line.json", &outside.to_string());
    setup.ok("adopt_model", json!({ "path": "line.json" }));
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" }))["problems"].as_array().unwrap().len(), 3);

    // Another change, a rename of what holds one, and other words for the enum leave them be.
    setup.ok("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": 9, "y": 0 } }] }));
    setup.ok("rename_instance", json!({ "path": "line.json", "name": "Work", "to": "Press" }));
    setup.ok("set_enums", json!({ "path": "line.json", "enums": [{ "name": "Colour", "words": ["red", "blue", "black"] }] }));
    // One more is refused, naming the new one alone, and so is another in place of an old one.
    let refused = setup.err("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Second", "class": "Station", "attributes": { "process_time": true } }] }));
    assert_wrong(&refused, &["Second".to_string()], "a second one");
    let refused = setup.err("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Press", "attribute": "capacity", "value": "lots" }] }));
    assert_wrong(&refused, &["Press".to_string()], "another in its place");

    let mend = |name: &str, attribute: &str, value: Value| setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] }))["problems"].clone();
    assert_eq!(mend("Press", "process_time", json!("20s")), 2);
    assert_eq!(mend("Press", "capacity", Value::Null), 1);
    assert_eq!(mend("In", "mu_values", json!({ "colour": "black" })), 0);
}

#[test]
fn enums_are_defined_given_other_words_renamed_and_removed() {
    let setup = line("wrong-types-enums");
    setup.ok("add_expectations", json!({ "path": "line.json", "expectations": [{ "id": "e1", "text": "Work.entering_mu.colour = blue", "scenarios": ["Base"] }] }));
    // A new one, and more words for one there is, in one call.
    let output = setup.ok("set_enums", json!({ "path": "line.json", "enums": [{ "name": "Size", "words": ["small", "large"] }, { "name": "Colour", "words": ["red", "blue", "black"] }] }));
    assert_eq!((&output["changed"], &output["valid"]), (&json!(2), &json!(true)), "{output}");
    assert_eq!(saved(&setup)["enums"], json!({ "Colour": ["red", "blue", "black"], "Size": ["small", "large"] }));

    // A word a value has can't go, and an enum an MU attribute is of can't either.
    let refused = setup.err("set_enums", json!({ "path": "line.json", "enums": [{ "name": "Colour", "words": ["red", "black"] }] }));
    assert_eq!(refused["problems"][0]["message"], "\"blue\" is not a Colour (red or black)", "{refused}");
    assert_eq!(refused["problems"][0]["change"], "enums/0 (Colour)", "{refused}");
    let refused = setup.err("set_enums", json!({ "path": "line.json", "enums": [{ "name": "Colour", "words": [] }] }));
    assert!(refused["message"].as_str().unwrap().contains("the enum `Colour` is the type of `Part.colour`"), "{refused}");
    setup.ok("set_enums", json!({ "path": "line.json", "enums": [{ "name": "Size", "words": [] }] }));

    // A word is renamed wherever it is used, and so is the enum.
    setup.ok("rename_enum", json!({ "path": "line.json", "name": "Colour", "word": "blue", "to": "navy" }));
    let output = setup.ok("rename_enum", json!({ "path": "line.json", "name": "Colour", "to": "Paint" }));
    assert_eq!(output["valid"], true, "{output}");
    let now = saved(&setup);
    assert_eq!(now["enums"], json!({ "Paint": ["red", "navy", "black"] }));
    assert_eq!(now["classes"][0]["attributes"]["own_attributes"]["colour"]["type"], "Paint");
    assert_eq!(now["instances"][0]["attributes"]["mu_values"]["colour"], "navy");
    assert_eq!(now["instances"][1]["attributes"]["process_time"]["rules"][0], "when mu.colour = navy then 30s");
    assert_eq!(now["expectations"][0]["text"], "Work.entering_mu.colour = navy");

    for (input, says) in [
        (json!({ "name": "Colour", "to": "Hue" }), "there is no enum `Colour`: there is `Paint`"),
        (json!({ "name": "Paint", "word": "green", "to": "lime" }), "`green` is no word of the enum `Paint`, which has `red`, `navy`, `black`"),
        (json!({ "name": "Paint", "word": "red", "to": "navy" }), "`navy` is a word of the enum `Paint` already"),
        (json!({ "name": "Paint", "word": "red", "to": "red and blue" }), "`red and blue` can't be an enum's word"),
        (json!({ "name": "Paint", "to": "Int" }), "`Int` is one of crabsim's own types"),
        (json!({ "name": "robots/Paint", "to": "Hue" }), "is an enum of the library `robots`, which only its draft changes"),
    ] {
        let mut input = input;
        input["path"] = json!("line.json");
        let refused = setup.err("rename_enum", input);
        assert!(refused["message"].as_str().unwrap().contains(says), "{refused}");
    }
    // One step of the history each.
    setup.ok("undo_model", json!({ "path": "line.json" }));
    assert!(saved(&setup)["enums"].get("Colour").is_some());
}

#[test]
fn an_agent_reads_an_attributes_type_its_ways_and_its_words() {
    let setup = line("wrong-types-read");
    let of = |target: Value, all: bool| setup.ok("get_attributes", json!({ "path": "line.json", "target": target, "all": all }));
    let attribute = |got: &Value, name: &str| got["attributes"].as_array().unwrap().iter().find(|found| found["attribute"] == name).unwrap_or_else(|| panic!("no {name}: {got}")).clone();
    let work = of(json!({ "instance": "Work" }), true);
    let time = attribute(&work, "process_time");
    assert_eq!((&time["type"], &time["given_by"]), (&json!("Time"), &json!(["lines", "table", "function"])));
    assert_eq!(attribute(&work, "start")["words"], json!(["individual", "batch"]));
    assert_eq!(attribute(&work, "detour")["type"], "Object");
    assert!(attribute(&work, "failures")["type"].as_str().unwrap().starts_with("List<{name: String, stream: Int, time_basis: TimeBasis, availability: Share"));
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "failures", "value": [] }] }));
    assert_eq!(attribute(&of(json!({ "instance": "Work" }), false), "failures")["type"], "List<{name, stream, time_basis, availability, repair_time, time_between_failures}>");
    let part = of(json!({ "class": "Part" }), false);
    assert_eq!((&part["own"][0]["type"], &part["own"][0]["words"]), (&json!("Colour"), &json!(["red", "blue"])), "{part}");
    let described = setup.ok("describe_model", json!({ "path": "line.json" }));
    assert_eq!(described["enums"], json!([{ "name": "Colour", "words": ["red", "blue"] }]));
}

#[test]
fn a_library_s_draft_defines_enums_and_takes_no_value_of_a_wrong_type() {
    let (folder, home) = (TempFolder::new("wrong-types-library"), TempFolder::new("wrong-types-library-home"));
    let robots = json!({ "format_version": 2, "name": "robots", "version": 1, "enums": { "Colour": ["red", "blue"] }, "classes": [
        { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "colour": { "type": "Colour" } } } },
        { "name": "Cell", "parent": "Station" }
    ] });
    home.write("libraries/robots/v1/library.json", &robots.to_string());
    let mut settings = Settings::new(&folder.path, Source::Cli);
    settings.home = Some(home.path.clone());
    let user = Catalogue::open(settings).unwrap();
    let model = json!({ "format_version": 5, "libraries": { "robots": 1 }, "instances": [{ "name": "In", "class": "Source", "attributes": { "mu_class": "robots/Part", "mu_values": { "colour": "blue" } } }], "connections": [] });
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    let library = || user.call("get_library", json!({ "path": "line.json", "library": "robots" })).unwrap();
    assert_eq!(library()["enums"], json!({ "robots/Colour": ["red", "blue"] }));
    let part = user.call("get_attributes", json!({ "path": "line.json", "target": { "class": "robots/Part" } })).unwrap();
    assert_eq!((&part["own"][0]["type"], &part["own"][0]["words"]), (&json!("robots/Colour"), &json!(["red", "blue"])), "{part}");

    let refused = user.call("set_enums", json!({ "path": "line.json", "enums": [{ "name": "robots/Colour", "words": ["red"] }] })).unwrap_err();
    assert!(refused.message.contains("set_enums with `library` \"robots\" and the name `Colour`"), "{refused}");
    user.call("set_enums", json!({ "path": "line.json", "library": "robots", "enums": [{ "name": "Colour", "words": ["red", "blue", "black"] }, { "name": "Size", "words": ["small"] }] })).unwrap();
    assert_eq!(library()["enums"], json!({ "robots/Colour": ["red", "blue", "black"], "robots/Size": ["small"] }));

    // A word the model's own value has can't go from the draft either.
    let before = library();
    let refused = user.call("set_enums", json!({ "path": "line.json", "library": "robots", "enums": [{ "name": "Colour", "words": ["red"] }] })).unwrap_err();
    assert!(refused.problems[0].message.contains("\"blue\" is not a robots/Colour (red)"), "{refused}");
    for value in [json!(true), json!("soon"), json!(5)] {
        let refused = user.call("set_class_values", json!({ "path": "line.json", "library": "robots", "values": [{ "name": "Cell", "attribute": "process_time", "value": value }] })).unwrap_err();
        assert!(!refused.problems.is_empty(), "{refused}");
    }
    assert_eq!(library(), before, "nothing of a refused call stays");
}
