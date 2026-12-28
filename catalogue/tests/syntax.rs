//! The syntax operation (spec issue 172's PR 3) through `call(name, JSON)`, as an agent uses it:
//! the form of each kind of line or value with examples, every example read by crabsim's own
//! reader as its meaning says, and refusals and `get_status`'s next step naming it.

mod common;

use common::Setup;
use crabsim_model::expect::{Check, Target};
use crabsim_model::rules::{Line, TimeLine};
use crabsim_model::LayoutRule;
use serde_json::{json, Value};

const KINDS: [&str; 13] = ["expectation", "entering_mu", "distribution_rules", "process_time_rules", "failures", "work_plan", "time", "on_change", "scenario", "types", "hall", "layout_rule", "table"];

fn examples(setup: &Setup, kind: &str) -> Vec<(String, String)> {
    let syntax = setup.ok("syntax", json!({ "kind": kind }));
    syntax["examples"].as_array().unwrap().iter().map(|example| (example["text"].as_str().unwrap().to_string(), example["means"].as_str().unwrap().to_string())).collect()
}

#[test]
fn syntax_gives_the_form_of_each_kind_with_examples() {
    let setup = Setup::agent("syntax-kinds");
    for kind in KINDS {
        let syntax = setup.ok("syntax", json!({ "kind": kind }));
        assert_eq!(syntax["kind"], kind);
        for field in ["what", "form"] {
            assert!(syntax[field].as_str().is_some_and(|text| text.len() > 20), "{kind}'s {field}: {syntax}");
        }
        let examples = syntax["examples"].as_array().unwrap();
        assert!(examples.len() >= 2, "{kind}: {syntax}");
        for example in examples {
            assert!(example["text"].as_str().is_some_and(|text| !text.is_empty()) && example["means"].as_str().is_some_and(|text| !text.is_empty()), "{kind}: {example}");
        }
        assert!(!syntax["notes"].as_array().unwrap().is_empty(), "{kind}: {syntax}");
    }
    // The operation is read-only, and an unknown kind is refused naming the kinds there are.
    let effect = serde_json::to_value(setup.catalogue.operations().find(|operation| operation.name == "syntax").unwrap().effect).unwrap();
    assert_eq!(effect, "read_only");
    let refused = setup.err("syntax", json!({ "kind": "colour" }));
    assert_eq!(refused["kind"], "invalid_input", "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("entering_mu"), "{refused}");
}

#[test]
fn every_line_it_gives_as_an_example_reads_as_written() {
    let setup = Setup::new("syntax-lines");
    for kind in ["expectation", "entering_mu"] {
        for (text, _) in examples(&setup, kind) {
            let check = Check::parse(&text).unwrap_or_else(|error| panic!("{kind}: {text}: {error}"));
            assert_eq!(check.text(), text, "{kind}: the example is written canonical");
            assert_eq!(check.about_entering(), kind == "entering_mu", "{kind}: {text}");
        }
    }
    for (text, _) in examples(&setup, "layout_rule") {
        let rule = LayoutRule::parse(&text).unwrap_or_else(|| panic!("{text}")).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!(rule.text(), text);
    }
    for (text, _) in examples(&setup, "distribution_rules") {
        let line = Line::parse(&text).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!(line.text(), text);
    }
    for (text, _) in examples(&setup, "process_time_rules") {
        let line = TimeLine::parse(&text).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!(line.text(), text);
    }
}

/// A line of Saw, Mill, Inspection and the Welding Station Weld 1 into Shipping, with a Frame MU
/// class made by Frames, its `work_plan` `plan` and Mill's `failures` `failures`.
fn model_with(plan: Value, failures: Value) -> String {
    json!({
        "format_version": 5,
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "work_plan": plan } },
            { "name": "Welding", "parent": "Station", "attributes": { "process_time": "30" } }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "60", "mu_class": "Frame" } },
            { "name": "Saw", "class": "Station", "attributes": { "process_time": "20" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": "20", "failures": failures } },
            { "name": "Weld 1", "class": "Welding" },
            { "name": "Inspection", "class": "Station" },
            { "name": "Shipping", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Saw", "exit": 1, "entrance": 1 },
            { "from": "Saw", "to": "Mill", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Weld 1", "to": "Inspection", "exit": 1, "entrance": 1 },
            { "from": "Inspection", "to": "Shipping", "exit": 1, "entrance": 1 }
        ]
    })
    .to_string()
}

#[test]
fn every_failures_list_and_work_plan_it_gives_as_an_example_is_valid_in_a_model() {
    let setup = Setup::new("syntax-values");
    for (text, means) in examples(&setup, "failures") {
        let failures: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        let checked = setup.ok("validate_model", json!({ "text": model_with(json!([{ "at": "Saw" }]), failures) }));
        assert_eq!(checked["problems"], json!([]), "{text} ({means})");
    }
    for (text, means) in examples(&setup, "work_plan") {
        let plan: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        let checked = setup.ok("validate_model", json!({ "text": model_with(plan, json!([])) }));
        assert_eq!(checked["problems"], json!([]), "{text} ({means})");
    }
}

#[test]
fn every_hall_it_gives_as_an_example_is_one_set_layout_takes() {
    let setup = Setup::new("syntax-halls");
    for (text, means) in examples(&setup, "hall") {
        let hall: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        let set = setup.ok("set_layout", json!({ "path": "layouts/hall.json", "hall": hall }));
        assert_eq!(set.get("warnings"), None, "{text} ({means})");
    }
}

#[test]
fn every_value_it_gives_as_an_example_of_a_type_is_of_its_attributes_type() {
    use crabsim_model::{Attribute, Enum, Model, BUILT_IN_CLASSES};
    let setup = Setup::new("syntax-types");
    let mut model = Model { enums: vec![Enum::new("Colour", &["red", "blue"])], ..Model::default() };
    let mut names = Vec::new();
    for (text, means) in examples(&setup, "types") {
        let given: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        for (name, value) in given.as_object().unwrap() {
            let attribute = Attribute::ALL.into_iter().find(|attribute| attribute.name() == name).unwrap_or_else(|| panic!("{text}: no attribute `{name}`"));
            let built_in = BUILT_IN_CLASSES.into_iter().find(|built_in| attribute.applies_to(built_in)).unwrap();
            assert_eq!(model.wrong_types(attribute, built_in, value), [], "{text} ({means})");
            names.push(name.clone());
            // The next one gives values of what this one declares.
            if attribute == Attribute::OwnAttributes {
                let file = json!({ "format_version": 5, "enums": { "Colour": ["red", "blue"] }, "classes": [{ "name": "Part", "parent": "MU", "attributes": given }], "instances": [], "connections": [] });
                model = crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{text}: {problems:?}"));
            }
        }
    }
    assert!(names.len() > 8 && names.contains(&"mu_values".to_string()), "{names:?}");
}

#[test]
fn every_table_it_gives_as_an_example_is_valid_in_a_model_and_its_lookup_reads_it() {
    let setup = Setup::new("syntax-tables");
    let examples = examples(&setup, "table");
    let first: Value = serde_json::from_str(&examples[0].0).unwrap();
    for (text, means) in examples {
        let attributes: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        let mut model: Value = serde_json::from_str(&model_with(json!([{ "at": "Saw" }]), json!([]))).unwrap();
        model["classes"].as_array_mut().unwrap().push(json!({ "name": "Door", "parent": "MU" }));
        let instances = model["instances"].as_array_mut().unwrap();
        if attributes.get("process_time").is_some() {
            instances[2]["attributes"] = attributes;
            instances.push(json!({ "name": "Cycle times", "class": "Table", "attributes": first }));
        } else if attributes.get("orders").is_some() {
            instances[0]["attributes"] = attributes;
            instances.push(json!({ "name": "Orders", "class": "Order list" }));
        } else {
            let class = if attributes.get("value_type").is_some() { "List" } else if attributes.get("columns").is_some() { "Table" } else { "Order list" };
            instances.push(json!({ "name": "Plans", "class": class, "attributes": attributes }));
        }
        setup.ok("write_model", json!({ "path": "line.json", "text": model.to_string(), "overwrite": true }));
        let checked = setup.ok("validate_model", json!({ "path": "line.json" }));
        assert_eq!(checked["problems"], json!([]), "{text} ({means})");
        if text.contains("Steps") {
            let steps = setup.ok("get_rows", json!({ "path": "line.json", "table": "Plans[Steps, Frame]" }));
            assert_eq!(steps["rows"], json!([["clean", "00:00:10"], ["dry", "00:00:20"]]));
        }
    }
}

#[test]
fn every_observer_it_gives_as_an_example_is_valid_on_an_object_an_instance_or_an_mu_class() {
    let setup = Setup::new("syntax-observers");
    for (text, means) in examples(&setup, "on_change") {
        let rows: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{text} is JSON: {error}"));
        // An MU class's example is about an attribute, an instance's about its class's row; the
        // others about a Station's own.
        let mut model: Value = serde_json::from_str(&model_with(json!([{ "at": "Saw" }]), json!([]))).unwrap();
        if means.starts_with("on an MU class") {
            model["classes"][0]["attributes"]["own_attributes"] = json!({ "quality": { "type": "String", "default": "good" } });
            model["classes"][0]["attributes"]["on_change"] = rows;
            model["instances"][0]["attributes"]["mu_values"] = json!({ "quality": "scrap" });
        } else if means.starts_with("on an instance") {
            model["classes"][1]["attributes"]["on_change"] = json!({ "blocked": { "function": "lines.down_or_up" } });
            model["instances"][3]["attributes"]["on_change"] = rows;
        } else {
            model["instances"][2]["attributes"]["on_change"] = rows;
        }
        // The rows are checked as the file is read; the module only once it is built with code.
        let checked = setup.ok("validate_model", json!({ "text": model.to_string() }));
        let about_rows: Vec<&Value> = checked["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|problem| problem["pointer"].as_str().unwrap().contains("/on_change") && !problem["message"].as_str().unwrap().starts_with("there is no code module"))
            .collect();
        assert!(about_rows.is_empty(), "{text} ({means}): {checked}");
    }
}

#[test]
fn every_time_it_gives_as_an_example_is_read_the_same_in_a_model_file_and_a_line() {
    let setup = Setup::new("syntax-times");
    for (text, means) in examples(&setup, "time") {
        let in_file = crabsim::time::parse_time(&text).unwrap_or_else(|| panic!("a model file reads `{text}`: {means}"));
        let line = Check::parse(&format!("Shipping.mean_lead_time_s since start <= {text}")).unwrap_or_else(|error| panic!("a line reads `{text}`: {error}"));
        let Target::Number { value, .. } = line.target else { panic!("`{text}` is a number of seconds in a line: {line:?}") };
        assert_eq!(value, in_file.as_secs_f64(), "{text}: {means}");
    }
    // What the notes say a model file saves, it saves; and what they say it refuses, it refuses.
    let syntax = setup.ok("syntax", json!({ "kind": "time" }));
    let notes = syntax["notes"].to_string();
    assert!(notes.contains("`\\\"00:05:00\\\"`") && notes.contains("`1h 30min` is refused"), "{notes}");
    let mut model: Value = serde_json::from_str(&model_with(json!([{ "at": "Saw", "process_time": "300s" }]), json!([]))).unwrap();
    model["scenarios"] = json!([{ "name": "Late", "warm_up": "1.5h" }]);
    setup.ok("write_model", json!({ "path": "times.json", "text": model.to_string() }));
    let saved: Value = serde_json::from_str(setup.ok("read_model", json!({ "path": "times.json" }))["text"].as_str().unwrap()).unwrap();
    assert_eq!(saved["scenarios"][0]["warm_up"], "01:30:00", "{saved}");
    assert!(saved.to_string().contains(r#""process_time":"00:05:00""#), "{saved}");
    model["scenarios"] = json!([{ "name": "Late", "warm_up": "1h 30min" }]);
    let checked = setup.ok("validate_model", json!({ "text": model.to_string() }));
    assert!(checked["problems"].as_array().unwrap().iter().any(|problem| problem["pointer"] == "/scenarios/0/warm_up"), "{checked}");
}

#[test]
fn a_refused_line_or_value_names_the_kind_syntax_gives_its_form_for() {
    let setup = Setup::new("syntax-refusals");
    setup.ok("write_model", json!({ "path": "line.json", "text": model_with(json!([{ "at": "Saw" }]), json!([])) }));
    for (change, kind) in [
        (json!({ "change": "add_expectation", "text": "Mill.working_share since start >= 60" }), "expectation"),
        (json!({ "change": "add_expectation", "text": "Weld 1.entering_mu.class always = Frame" }), "expectation"),
        (json!({ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "distribution", "value": { "rules": ["when class = Frame then go to Weld 1"] } }), "distribution_rules"),
        (json!({ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "process_time", "value": { "rules": ["when class = Frame then 30 parsecs"], "default": "20" } }), "process_time_rules"),
        (json!({ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "failures", "value": [{ "name": "Wear", "availability": 1.5, "repair_time": { "constant": "1:00" } }] }), "failures"),
        (json!({ "change": "set_attribute", "target": { "class": "Frame" }, "attribute": "work_plan", "value": [{ "where": "Saw" }] }), "work_plan"),
        (json!({ "change": "set_attribute", "target": { "instance": "Saw" }, "attribute": "process_time", "value": "2 hours" }), "time"),
        (json!({ "change": "set_attribute", "target": { "class": "Table" }, "attribute": "row_index", "value": "Part" }), "table"),
        (json!({ "change": "set_attribute", "target": { "instance": "Frames" }, "attribute": "orders", "value": "Mill" }), "table"),
        (json!({ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "on_change", "value": { "broken": { "function": "routing.report", "with": {} } } }), "on_change"),
        (json!({ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "on_change", "value": { "code": { "function": "routing.report", "with": {} }, "when": ["state = failed"] } }), "on_change"),
    ] {
        let refused = setup.err("edit_model", json!({ "path": "line.json", "changes": [change.clone()] }));
        let message = refused["message"].as_str().unwrap();
        assert!(message.contains("syntax") && message.contains(&format!("`{kind}`")), "{change}: {refused}");
    }
}

#[test]
fn get_status_names_syntax_where_an_agent_writes_lines() {
    let setup = Setup::agent("syntax-status");
    setup.ok("claim_model", json!({ "path": "line.json", "goal": "a line", "doing": "writing it" }));
    setup.ok("write_model", json!({ "path": "line.json", "text": model_with(json!([{ "at": "Saw" }]), json!([])) }));
    let status = setup.ok("get_status", json!({ "path": "line.json" }));
    let next = status["next"].as_str().unwrap();
    assert!(next.contains("syntax"), "{next}");
}
