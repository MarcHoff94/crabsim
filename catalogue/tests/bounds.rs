//! Bounds and reference figures (ADR 0030), through `call(name, JSON)`: an agent learns from
//! get_status and validate_model, before anything runs, that an expectation can't be met, and
//! what to do about it; a reference figure is judged by its tolerance.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

/// Source every 10 s, Press A 8 s, then a Drain: at most 360 MUs an hour.
fn line(expectations: Value) -> Value {
    json!({
        "format_version": 3,
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Press A", "class": "Station", "attributes": { "process_time": "8" } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press A", "exit": 1, "entrance": 1 },
            { "from": "Press A", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": expectations
    })
}

fn open(name: &str, model: &Value) -> (TempFolder, Catalogue) {
    let folder = TempFolder::new(name);
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    (folder, user)
}

fn status(catalogue: &Catalogue) -> Value {
    let status = catalogue.call("get_status", json!({ "path": "line.json", "full": true })).unwrap();
    common::assert_fits_its_schema(catalogue, "get_status", &status);
    status
}

fn expectation<'s>(status: &'s Value, id: &str) -> &'s Value {
    status["expectations"].as_array().unwrap().iter().find(|expectation| expectation["id"] == id).unwrap_or_else(|| panic!("no {id} in {status:#}"))
}

#[test]
fn an_agent_learns_before_anything_runs_that_a_line_cant_be_met_and_what_to_do() {
    let (folder, user) = open("bounds-agent", &line(json!([])));
    let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "agreeing" })).unwrap();
    common::edit(
            &agent,
            json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "a faster line", "drafts": [
                { "id": "fast", "text": "Out.throughput_per_hour since start >= 400/h" },
                { "id": "busy", "text": "Press A.working_share since start >= 70%" }
            ] }] }),
        )
        .unwrap();
    let seen = status(&agent);
    let drafts = &seen["requests"][0]["drafts"];
    let why = drafts[0]["scenarios"][0]["cannot_be_met"].as_str().expect("a bound");
    assert!(why.contains("In (an MU every 10s)") && why.contains("360/h"), "{why}");
    assert!(drafts[1]["scenarios"][0].get("cannot_be_met").is_none(), "{seen:#}");
    let next = seen["next"].as_str().unwrap();
    assert!(next.starts_with("crabsim works out that fast, drafted in r1, can't be met as the model is") && next.ends_with("revise it (set_draft; syntax gives the form of a line) before the user answers"), "{seen:#}");
    assert!(status(&user)["next"].as_str().unwrap().ends_with("ask for changes, decline it, or change the model"), "{:#}", status(&user));
    // validate_model says so in its warnings, at the draft.
    let validated = agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
    let warning = validated["warnings"].as_array().unwrap().iter().find(|warning| warning["pointer"] == "/requests/0/drafts/0/text").expect("a warning at the draft");
    assert_eq!(warning["name"], "fast");
    // Nothing ran to find it.
    let runs = user.call("query_results", json!({ "sql": "SELECT count(*) FROM runs" })).unwrap();
    assert_eq!(runs["rows"][0][0], 0);

    // Accepted anyway, the agent is to propose replacing it.
    user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let seen = status(&agent);
    assert_eq!(expectation(&seen, "fast")["scenarios"][0]["cannot_be_met"].as_str(), Some(why));
    let next = seen["next"].as_str().unwrap().to_string();
    assert!(next.contains("change the model, or propose a request whose drafts replace or remove it, giving your reason"), "{next}");
    assert!(status(&user)["next"].as_str().unwrap().ends_with("change the model, or change or remove it"), "{:#}", status(&user));
    // The user's answer isn't a change, so the agent proposes at once.
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": why, "drafts": [{ "id": "possible", "text": "Out.throughput_per_hour since start >= 350/h", "replaces": "fast" }] }] }))
        .unwrap();
    let next = status(&agent)["next"].as_str().unwrap().to_string();
    assert!(next.contains("propose a request whose drafts replace or remove it"), "fast is still agreed until the user answers r2: {next}");
    user.call("answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" })).unwrap();
    let next = status(&agent)["next"].as_str().unwrap().to_string();
    assert!(next.starts_with("validate the model"), "an agent validates before it checks (spec issue 353, PR E5): {next}");
    agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
    let next = status(&agent)["next"].as_str().unwrap().to_string();
    assert!(next.starts_with("run \"Without breakdowns\": run_scenarios"), "{next}");
}

#[test]
fn a_reference_figure_is_met_once_its_interval_lies_within_its_tolerance() {
    let mut model = line(json!([
        { "id": "measured", "text": "Out.mus_in since start = 8200 ± 3%", "stage": "validation", "source": "MES, October" },
        { "id": "too-tight", "text": "Out.mus_in since start = 8600 ± 1%", "stage": "validation", "source": "MES, October" }
    ]));
    // Press A fails now and then, so the runs differ, and it falls behind the Source: about 8200
    // MUs a day rather than 8640.
    model["instances"][1]["attributes"]["failures"] = json!([{ "name": "Wear", "availability": 0.95, "repair_time": { "erlang": { "mean": "00:01:00", "k": 2 } } }]);
    let (_folder, user) = open("bounds-reference", &model);
    let checked = user.call("run_scenarios", json!({ "path": "line.json", "names": ["With breakdowns"], "wait": 60, "full": true })).unwrap();
    assert_eq!(expectation(&checked["status"], "measured")["verdict"], "met", "{checked:#}");
    assert_eq!(expectation(&checked["status"], "measured")["source"], "MES, October");
    assert_eq!(expectation(&checked["status"], "too-tight")["verdict"], "not_met", "{checked:#}");
    let run = checked["runs"][0]["run"].as_str().unwrap();
    let results = user.call("run_results", json!({ "run": run })).unwrap();
    let measured = results["expectations"].as_array().unwrap().iter().find(|result| result["id"] == "measured").unwrap();
    assert_eq!((measured["value"].clone(), measured["tolerance"].clone(), measured["band"].clone()), (json!("8200"), json!("3%"), json!(["7954", "8446"])), "{measured:#}");
    let [low, high] = [&measured["ci95"][0], &measured["ci95"][1]].map(|value| value.as_str().unwrap().parse::<f64>().unwrap());
    assert!(7954.0 <= low && high <= 8446.0, "{measured:#}");
}
