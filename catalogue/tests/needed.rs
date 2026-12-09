//! The "needed" line (spec issue 255, PR 4) through the operations, as an agent calls them: a run
//! judges it, naming both mixes when the one reaching the Stations drifts, and `query_model`'s
//! `mix` works out the mix the model sends there without a run.

mod common;

use common::Setup;
use serde_json::{json, Value};

/// Frames every `frames` seconds and Doors every 100 s into Weld 1, then Out. A Weld works a Frame
/// 90 s and anything else 30 s. The line wants 48/h, a quarter of them Frames.
fn line(frames: u32) -> String {
    json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU" },
            { "name": "Door", "parent": "MU" },
            { "name": "Weld", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 90s"], "default": "30" } } }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": frames.to_string(), "mu_class": "Frame" } },
            { "name": "Doors", "class": "Source", "attributes": { "interval": "100", "mu_class": "Door" } },
            { "name": "Weld 1", "class": "Weld" },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Doors", "to": "Weld 1", "exit": 1, "entrance": 2 },
            { "from": "Weld 1", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": [{ "id": "welds", "text": "Weld.count = needed for 48/h, 25% Frame" }]
    })
    .to_string()
}

fn verdict(setup: &Setup) -> Value {
    let started = setup.ok("start_run", json!({ "model": "line.json", "length": "1d", "deterministic": true }));
    setup.catalogue.wait_for_runs();
    let results = setup.ok("run_results", json!({ "run": started["run"] }));
    results["expectations"][0].clone()
}

#[test]
fn a_run_judges_a_needed_line_and_names_both_mixes_when_it_drifts() {
    let setup = Setup::new("needed-run");
    setup.ok("write_model", json!({ "path": "line.json", "text": line(300) }));
    let met = verdict(&setup);
    assert_eq!(met["verdict"], "met", "{met:#}");
    assert_eq!(met["figure"], "count");

    setup.ok("write_model", json!({ "path": "line.json", "text": line(200), "overwrite": true }));
    let drifted = verdict(&setup);
    assert_eq!(drifted["verdict"], "not_met", "{drifted:#}");
    let advice = drifted["advice"].as_str().unwrap();
    assert!(advice.contains("was 33.33% Frame, 66.67% Door, the line's is 25% Frame, 75% Door"), "{advice}");
}

#[test]
fn query_model_works_out_the_mix_the_model_sends_to_a_class() {
    let setup = Setup::new("needed-mix");
    setup.ok("write_model", json!({ "path": "line.json", "text": line(200) }));
    let mix = setup.ok("query_model", json!({ "path": "line.json", "query": { "kind": "mix", "to": "Weld" } }));
    assert_eq!(mix["settled"], true, "{mix:#}");
    assert_eq!(mix["per_hour"], 54.0);
    assert_eq!(mix["mix"][0]["class"], "Frame");
    assert_eq!(mix["sources"][1]["reach"], "always");
    let welds = &mix["lines"][0];
    assert_eq!(welds["id"], "welds");
    assert_eq!(welds["line_mix"], "25% Frame, 75% Door");
    assert_eq!(welds["model_mix"], "33.33% Frame, 66.67% Door");
    assert_eq!(welds["drifts"], true);
    assert_eq!((welds["count"].clone(), welds["needed"].clone()), (json!(1), json!(1)));
    assert_eq!(welds["working"], "48/h × 45s mean ÷ capacity 1 = 0.6, so 1");

    let refused = setup.err("query_model", json!({ "path": "line.json", "query": { "kind": "mix", "to": "Welding" } }));
    assert!(refused.to_string().contains("no class or instance called `Welding`"), "{refused}");
}
