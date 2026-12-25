//! The vocabulary of figures, expectations in model files and their verdicts on runs and
//! experiments, through `call(name, JSON)` as an agent uses them (ADR 0030).

mod common;

use common::Setup;
use serde_json::{json, Value};

const IN: &str = "As it is";

/// A line where the Buffer fills, since Press B is slower than the Source, with a failing Mill
/// first: Source every 10 s, Mill 5 s failing 10% of the time, Press A 8 s, Buffer, Press B 12 s,
/// Drain.
///
/// Every line counts in the one scenario `IN`, `scenario` but for its name.
fn line(expectations: Value, scenario: Value) -> String {
    let mut scenario = scenario;
    scenario["name"] = json!(IN);
    json!({
        "format_version": 4,
        "classes": [{ "name": "Press", "parent": "Station" }],
        "instances": [
            { "name": "Source", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": "5", "failures": [
                { "name": "Wear", "availability": 0.9, "repair_time": { "erlang": { "mean": "0:05:00", "k": 2 } } }
            ] } },
            { "name": "Press A", "class": "Press", "attributes": { "process_time": "8" } },
            { "name": "Buffer", "class": "Buffer" },
            { "name": "Press B", "class": "Press", "attributes": { "process_time": "12" } },
            { "name": "Drain", "class": "Drain" }
        ],
        "connections": [
            { "from": "Source", "to": "Mill", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Press A", "exit": 1, "entrance": 1 },
            { "from": "Press A", "to": "Buffer", "exit": 1, "entrance": 1 },
            { "from": "Buffer", "to": "Press B", "exit": 1, "entrance": 1 },
            { "from": "Press B", "to": "Drain", "exit": 1, "entrance": 1 }
        ],
        "expectations": expectations.as_array().unwrap().iter().map(|line| { let mut line = line.clone(); line["scenarios"] = json!([IN]); line }).collect::<Vec<_>>(),
        "scenarios": [scenario]
    })
    .to_string()
}

/// An experiment in the scenario, which judges its lines.
fn run(setup: &Setup, input: Value) -> Value {
    let mut input = input;
    input["scenario"] = json!(IN);
    let run = setup.start(input);
    setup.finished(&run);
    setup.ok("run_results", json!({ "run": run }))
}

fn expectation<'r>(results: &'r Value, id: &str) -> &'r Value {
    results["expectations"].as_array().unwrap().iter().find(|expectation| expectation["id"] == id).unwrap_or_else(|| panic!("no {id} in {results:#}"))
}

#[test]
fn list_figures_gives_the_vocabulary_with_units_and_scopes() {
    let setup = Setup::agent("figures-list");
    let all = setup.ok("list_figures", json!({}));
    let names: Vec<&str> = all["figures"].as_array().unwrap().iter().map(|figure| figure["name"].as_str().unwrap()).collect();
    // Every statistic the store keeps is in the vocabulary.
    for statistic in crabsim_catalogue::STATISTICS.iter() {
        assert!(names.contains(statistic), "{statistic}");
    }
    let drain = setup.ok("list_figures", json!({ "of": "Drain" }));
    let throughput = drain["figures"].as_array().unwrap().iter().find(|figure| figure["name"] == "throughput_per_hour").unwrap();
    assert_eq!(throughput["unit"], "per hour");
    assert_eq!(throughput["scopes"], json!(["since start", "last <time>"]));
    assert!(throughput["of"].as_array().unwrap().contains(&json!("model")));
    // The model's own are three of a run, with scopes, and those a layout rule reads without one.
    let model = setup.ok("list_figures", json!({ "of": "model" }));
    let of_a_run = |figure: &&Value| !figure["scopes"].as_array().unwrap().is_empty();
    assert_eq!(model["figures"].as_array().unwrap().iter().filter(of_a_run).count(), 3);
    assert_eq!(model["figures"].as_array().unwrap().len(), 11);
    let mu = setup.ok("list_figures", json!({ "of": "MU" }));
    assert!(mu["figures"].as_array().unwrap().iter().any(|figure| figure["name"] == "next_destination"));
    let wrong = setup.err("list_figures", json!({ "of": "Robot" }));
    assert!(wrong["message"].as_str().unwrap().contains("Station"), "{wrong}");
}

#[test]
fn a_scenario_without_breakdowns_fails_nothing_takes_one_observation_and_judges_its_lines() {
    let setup = Setup::agent("figures-deterministic");
    let lines = json!([
            { "id": "presses", "text": "every Press.working_share since start >= 60%" },
            { "id": "mill", "text": "Mill.failed_share since start = 0%" },
            { "id": "rate", "text": "model.throughput_per_hour last 1h >= 299/h" },
            { "id": "full", "text": "Buffer.mus always <= 20" },
            { "id": "lead", "text": "Drain.mean_lead_time_s since start <= 30s" }
        ]);
    setup.folder.write("line.json", &line(lines.clone(), json!({ "length": "4:00:00", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] })));
    let results = run(&setup, json!({ "model": "line.json" }));
    assert_eq!(results["observations"], 1, "without randomness one is enough");
    assert_eq!(results["deterministic"], true);
    assert_eq!(expectation(&results, "presses")["verdict"], "met");
    assert_eq!(expectation(&results, "presses")["met"], "2 of 2");
    assert_eq!(expectation(&results, "mill")["verdict"], "met", "no failure without breakdowns");
    assert_eq!(expectation(&results, "rate")["verdict"], "met");
    assert_eq!(expectation(&results, "rate")["mean"], "300/h");
    assert_eq!(expectation(&results, "rate")["scope"], "last 1h");
    let full = expectation(&results, "full");
    assert_eq!(full["verdict"], "not_met");
    assert_eq!(full["violation"]["object"], "Buffer");
    assert_eq!(full["violation"]["value"], "21");
    assert!(full["violation"]["mu"].as_u64().is_some());
    let lead = expectation(&results, "lead");
    assert_eq!(lead["verdict"], "not_met");
    assert!(lead.get("advice").is_none(), "one deterministic observation decides: {lead}");
    let stored = setup.ok("query_results", json!({ "sql": format!("SELECT deterministic FROM runs WHERE id = '{}'", results["run"].as_str().unwrap()) }));
    assert_eq!(stored["rows"][0][0], 1);
    // The same model with randomness fails.
    setup.folder.write("random.json", &line(lines, json!({ "length": "4:00:00", "observations": 2 })));
    let random = run(&setup, json!({ "model": "random.json" }));
    assert_eq!(expectation(&random, "mill")["verdict"], "not_met");
}

#[test]
fn an_experiment_is_undecided_until_enough_observations_decide_it() {
    let setup = Setup::agent("figures-undecided");
    let runs = |observations: u32, limit: &str| {
        let path = format!("line-{observations}-{limit}.json");
        setup.folder.write(&path, &line(json!([{ "id": "mill", "text": format!("Mill.failed_share since start <= {limit}") }]), json!({ "length": "8:00:00", "observations": observations })));
        run(&setup, json!({ "model": path, "seed": 4 }))
    };
    let few = runs(3, "11%");
    let mill = expectation(&few, "mill");
    assert_eq!(mill["verdict"], "undecided", "{mill:#}");
    assert!(mill["advice"].as_str().unwrap().contains("more observations"), "{mill:#}");
    assert!(mill["ci95"][0].as_str().unwrap().ends_with('%'));
    let many = runs(200, "11%");
    assert_eq!(expectation(&many, "mill")["verdict"], "met", "{:#}", expectation(&many, "mill"));
    // One observation of a run with randomness holds only so far.
    let one = runs(1, "11%");
    assert!(expectation(&one, "mill")["advice"].as_str().unwrap().contains("so far"));
}

#[test]
fn a_stretch_longer_than_the_run_or_a_figure_without_a_value_is_an_error() {
    let setup = Setup::agent("figures-errors");
    setup.folder.write(
        "line.json",
        &line(json!([
            { "id": "stretch", "text": "Drain.mus_in last 2h >= 1" },
            { "id": "lead", "text": "Drain.mean_lead_time_s since start <= 1h" }
        ]), json!({ "length": "0:30", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] })),
    );
    // In 30 s nothing reaches the Drain.
    let results = run(&setup, json!({ "model": "line.json" }));
    assert_eq!(expectation(&results, "stretch")["verdict"], "error");
    assert_eq!(expectation(&results, "lead")["verdict"], "error");
    assert!(expectation(&results, "lead")["why"].as_str().unwrap().contains("no value"));
}

#[test]
fn expectations_are_added_changed_renamed_with_their_subject_and_removed() {
    let setup = Setup::new("figures-edit");
    setup.ok("write_model", json!({ "path": "line.json", "text": line(json!([]), json!({})) }));
    setup.ok("add_scenario", json!({ "path": "line.json", "name": "Without breakdowns" }));
    let edit = |changes: Value| setup.ok("edit_model", json!({ "path": "line.json", "changes": changes }));
    edit(json!([
        { "change": "add_expectation", "text": "Press A.working_share since start >= 60%" },
        { "change": "add_expectation", "id": "presses", "text": "every  Press.idle_share since start <= 50%", "assumptions": "one shift" }
    ]));
    let read = |setup: &Setup| crabsim_model::load(&setup.folder.read("line.json")).unwrap();
    let model = read(&setup);
    assert_eq!(model.expectations.iter().map(|expectation| expectation.id.as_str()).collect::<Vec<_>>(), ["e1", "presses"]);
    assert_eq!(model.expectations[1].text, "every Press.idle_share since start <= 50%");
    // Renaming an instance or a class renames it where an expectation names it.
    edit(json!([
        { "change": "rename_instance", "name": "Press A", "to": "Press 1" },
        { "change": "rename_class", "name": "Press", "to": "Former" }
    ]));
    let model = read(&setup);
    assert_eq!(model.expectations[0].text, "Press 1.working_share since start >= 60%");
    assert_eq!(model.expectations[1].text, "every Former.idle_share since start <= 50%");
    edit(json!([
        { "change": "set_expectation", "id": "presses", "scenarios": [IN], "assumptions": "" },
        { "change": "remove_expectation", "id": "e1" }
    ]));
    let model = read(&setup);
    assert_eq!(model.expectations.len(), 1);
    assert_eq!(model.expectations[0].scenarios, [IN]);
    assert_eq!(model.expectations[0].assumptions, None);
    // A line that doesn't read refuses the batch, saying where.
    let refused = setup.err("edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_expectation", "text": "Press 1.working_share since start >= 60" }] }));
    assert_eq!(refused["kind"], "invalid_model");
    assert!(refused.to_string().contains("/expectations/1/text"), "{refused}");
    assert!(refused.to_string().contains("percentage"), "{refused}");
    // Removing an instance an expectation names leaves a problem, so it is refused until the
    // expectation goes too.
    let removed = setup.err("edit_model", json!({ "path": "line.json", "changes": [{ "change": "remove_instance", "name": "Mill" }, { "change": "add_expectation", "id": "m", "text": "Mill.idle_share since start <= 10%" }] }));
    assert_eq!(removed["kind"], "invalid_model");
    let unknown = setup.err("edit_model", json!({ "path": "line.json", "changes": [{ "change": "remove_expectation", "id": "nope" }] }));
    assert!(unknown.to_string().contains("there are presses"), "{unknown}");
}
