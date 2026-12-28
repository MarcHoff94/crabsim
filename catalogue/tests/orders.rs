//! Order lists (ADR 0044, spec issue 403) through the operations there are for objects, attributes
//! and rows: an agent sets one up, a run works it off, and what else reads a model knows of it.

mod common;

use common::Setup;
use crabsim_catalogue::commands::complete;
use serde_json::{json, Value};

/// In -> Mill -> Out, making MUs of the built-in class, with the MU classes Frame and Door.
fn milling(name: &str) -> Setup {
    let setup = Setup::new(name);
    let text = json!({
        "format_version": 5,
        "classes": [{ "name": "Frame", "parent": "MU", "attributes": { "own_attributes": { "weight": { "type": "Float" } } } }, { "name": "Door", "parent": "MU" }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 30s"], "default": "20" } } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    setup.ok("write_model", json!({ "path": "line.json", "text": text.to_string() }));
    setup
}

fn saved(setup: &Setup) -> Value {
    serde_json::from_str(&setup.folder.read("line.json")).unwrap()
}

fn commands(setup: &Setup, line: &str) -> Value {
    setup.ok("run_commands", json!({ "path": "line.json", "commands": line }))
}

/// The same with an order list of 3 frames and 2 doors.
fn ordered(name: &str) -> Setup {
    let setup = milling(name);
    commands(&setup, "add Order list as Orders at 0 5; set In.orders Orders");
    setup.ok("add_rows", json!({ "path": "line.json", "table": "Orders", "rows": [["Frame", 3, null], { "Product": "Door", "Count": 2 }] }));
    setup
}

#[test]
fn an_agent_sets_up_an_order_list_and_a_run_works_it_off() {
    let setup = ordered("orders-setup");
    let file = saved(&setup);
    assert_eq!(file["instances"][0]["attributes"], json!({ "interval": "00:01:00", "orders": "Orders" }));
    assert_eq!(file["instances"][3]["attributes"], json!({ "rows": [["Frame", 3, null], ["Door", 2, null]] }));
    let rows = setup.ok("get_rows", json!({ "path": "line.json", "table": "Orders" }));
    assert_eq!(rows["columns"].as_array().unwrap().iter().map(|column| column["heading"].as_str().unwrap()).collect::<Vec<_>>(), ["Product", "Count", "Start"]);
    commands(&setup, "set Orders[Start, #2] 1h; set In.repeat_orders false");
    assert_eq!(saved(&setup)["instances"][3]["attributes"]["rows"], json!([["Frame", 3, null], ["Door", 2, "01:00:00"]]));
    assert_eq!(setup.ok("validate_model", json!({ "path": "line.json" })), json!({ "valid": true, "problems": [], "warnings": [], "changed_outside": false }));
    let run = setup.start(json!({ "model": "line.json", "length": "8h", "observations": 1 }));
    setup.finished(&run);
    let made = setup.ok("query_results", json!({ "sql": format!("SELECT value FROM statistics WHERE run = '{run}' AND object = 'Out' AND statistic = 'mus_in'") }));
    assert_eq!(made["rows"][0][0].as_f64(), Some(5.0), "{made}");
}

#[test]
fn a_change_that_breaks_the_orders_is_refused_or_found_by_validating() {
    for (name, input, says) in [
        ("add_rows", json!({ "table": "Orders", "rows": [["Frame", null, null]] }), "no `Count`"),
        ("add_rows", json!({ "table": "Orders", "rows": [["Gate", 1, null]] }), "Gate"),
        ("set_cells", json!({ "table": "Orders", "cells": [{ "column": "Count", "row": "#1", "value": "many" }] }), "Int"),
        ("remove_instances", json!({ "names": ["Orders"] }), "there is no object `Orders`"),
        ("run_commands", json!({ "commands": "set In.limit 5" }), "leave out `limit`"),
        ("run_commands", json!({ "commands": "set In.orders Mill" }), "`Mill` is of class `Station`"),
    ] {
        let setup = ordered("orders-broken");
        let mut asked = input;
        asked["path"] = json!("line.json");
        let answer = common::call(&setup.catalogue, name, asked.clone());
        let said = match &answer {
            Ok(answer) => {
                assert_eq!(answer["valid"], false, "{name} {asked}: {answer}");
                setup.ok("validate_model", json!({ "path": "line.json" })).to_string()
            }
            Err(refused) => refused.to_json().to_string(),
        };
        assert!(said.contains(says), "{name} {asked}: {said}");
    }
}

#[test]
fn an_mu_class_that_is_ordered_is_never_removed_with_its_orders() {
    let setup = ordered("orders-class");
    setup.ok("edit_model", json!({ "path": "line.json", "changes": [
        { "change": "add_class", "name": "Oak door", "parent": "Door" },
        { "change": "add_class", "name": "Standing orders", "parent": "Order list", "attributes": { "rows": [["Oak door", 1, null]] } }
    ] }));
    for commands in ["class remove Door", "class remove Oak door"] {
        let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": commands }));
        assert!(refused["message"].as_str().unwrap().contains("`Standing orders`"), "{refused}");
    }
    for delete_dependents in [false, true] {
        let refused = setup.err("remove_classes", json!({ "path": "line.json", "names": ["Door"], "delete_dependents": delete_dependents }));
        assert!(refused["message"].as_str().unwrap().contains("`Orders`, `Standing orders` have orders of `Door`"), "{refused}");
    }
    setup.ok("remove_classes", json!({ "path": "line.json", "names": ["Standing orders"] }));
    setup.ok("remove_rows", json!({ "path": "line.json", "table": "Orders", "rows": ["#2"] }));
    setup.ok("remove_classes", json!({ "path": "line.json", "names": ["Door"], "delete_dependents": true }));
}

#[test]
fn the_models_own_values_for_order_lists_are_in_the_chain_once() {
    let setup = ordered("orders-chain");
    commands(&setup, "set Order list.description Planned");
    let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": "Orders" } }));
    assert_eq!(got["chain"], json!(["Order list", "Table"]));
}

#[test]
fn an_order_list_stands_below_the_tables() {
    let setup = ordered("orders-classes");
    let tree = setup.ok("query_model", json!({ "path": "line.json", "query": { "kind": "class_tree" } }));
    let node = |name: &str| tree["classes"].as_array().unwrap().iter().find(|class| class["name"] == name).unwrap().clone();
    assert_eq!((&node("Order list")["parent"], &node("Order list")["depth"], &node("Order list")["instances_direct"]), (&json!("Table"), &json!(1), &json!(1)));
    assert_eq!((&node("Table")["derived"], &node("Table")["instances_total"]), (&json!(["Order list"]), &json!(1)));
    let described = setup.ok("describe_model", json!({ "path": "line.json" }));
    assert_eq!((&described["unreachable"]["count"], &described["dead_ends"]["count"]), (&json!(0), &json!(0)));
    // It connects to nothing.
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "connect Mill > Orders" }));
    assert!(refused["message"].as_str().unwrap().contains("table"), "{refused}");
}

#[test]
fn the_way_and_mix_of_what_is_ordered_are_answered() {
    let setup = ordered("orders-mix");
    let mix = setup.ok("query_model", json!({ "path": "line.json", "query": { "kind": "mix", "to": "Mill" } }));
    let sources: Vec<(&str, &str)> = mix["sources"].as_array().unwrap().iter().map(|source| (source["source"].as_str().unwrap(), source["mu_class"].as_str().unwrap())).collect();
    assert_eq!(sources, [("In", "Frame"), ("In", "Door")], "{mix}");
    assert_eq!((&mix["settled"], mix.get("open_orders")), (&json!(true), None));
    commands(&setup, "set Orders[Start, #2] 1h");
    let waiting = setup.ok("query_model", json!({ "path": "line.json", "query": { "kind": "mix", "to": "Mill" } }));
    assert_eq!((&waiting["settled"], &waiting["open_orders"]), (&json!(false), &json!(["In"])));
    let paths = |setup: &Setup| setup.ok("query_model", json!({ "path": "line.json", "query": { "kind": "paths", "from": "In", "to": "Out" } }));
    assert_eq!(paths(&setup).get("mu_class").unwrap_or(&Value::Null), &Value::Null);
    setup.ok("remove_rows", json!({ "path": "line.json", "table": "Orders", "rows": ["#1"] }));
    assert_eq!(paths(&setup)["mu_class"], "Door");
}

#[test]
fn the_command_line_offers_the_order_lists_there_are() {
    let setup = ordered("orders-complete");
    let model = crabsim_model::load(&setup.folder.read("line.json")).unwrap();
    assert_eq!(complete("set In.orders ", &model, &[]), ["set In.orders Orders"]);
    assert_eq!(complete("set In.ord", &model, &[]), ["set In.orders "]);
    assert!(complete("add Ord", &model, &[]).contains(&"add Order list".to_string()));
}
