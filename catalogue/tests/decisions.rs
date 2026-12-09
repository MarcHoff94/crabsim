//! The decision record (ADR 0030, spec issue 162's PR 6) through `call(name, JSON)`, as an agent
//! reads it: `get_decisions` runs an observation of a stored run again with the record on and
//! gives the decisions asked for, by MU, by object and by time, the same as the run made them.

mod common;

use common::Setup;
use crabsim::decisions::made;
use crabsim::{OccurrenceType, Recording, SimTime};
use serde_json::{json, Value};

/// Frames and totes into a Split deciding by rules that read figures since start, so a warm-up
/// clearing them matters, then Line A, whose process time is lines, or Line B, which fails at
/// random, so each observation differs, then Shipping. A tote is offered to both Lines: a rule
/// waiting for one alone can wait for ever once the rules' answer changes while it waits.
fn split() -> String {
    json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "length": 1.2 } },
            { "name": "Tote", "parent": "MU" }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "70", "mu_class": "Frame" } },
            { "name": "Totes", "class": "Source", "attributes": { "interval": "30", "mu_class": "Tote" } },
            { "name": "Split", "class": "Station", "attributes": { "process_time": "0", "distribution": { "rules": [
                "when class = Frame then to Line A",
                "when Line A.working_share since start > Line B.working_share since start then smallest working_share since start",
                "otherwise smallest mus now"
            ], "default": "round_robin" } } },
            { "name": "Line A", "class": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 40s"], "default": "25s" } } },
            { "name": "Line B", "class": "Station", "attributes": { "process_time": "20", "failures": [{ "name": "Breakdowns", "availability": 0.8, "repair_time": { "erlang": { "mean": "00:02:00", "k": 2 } } }] } },
            { "name": "Shipping", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Split", "exit": 1, "entrance": 1 },
            { "from": "Totes", "to": "Split", "exit": 1, "entrance": 2 },
            { "from": "Split", "to": "Line A", "exit": 1, "entrance": 1 },
            { "from": "Split", "to": "Line B", "exit": 2, "entrance": 1 },
            { "from": "Line A", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Line B", "to": "Shipping", "exit": 1, "entrance": 2 }
        ]
    })
    .to_string()
}

/// A run of three observations of 4 hours after a warm-up of 1 hour, done.
fn ran(setup: &Setup, model: &str) -> String {
    setup.folder.write("split.json", model);
    let run = setup.start(json!({ "model": "split.json", "seed": 7, "length": "4h", "warm_up": "1h", "observations": 3 }));
    assert_eq!(setup.finished(&run)["state"], "done");
    run
}

/// Observation `k` of that run, made again here with the engine alone: each decision in words.
fn independently(model: &str, k: u32, until: SimTime) -> Vec<crabsim_model::DecisionWords> {
    independently_as(model, k, until, false)
}

fn independently_as(model: &str, k: u32, until: SimTime, deterministic: bool) -> Vec<crabsim_model::DecisionWords> {
    let model = crabsim_model::load(model).unwrap();
    let description = model.to_description();
    let seed = crabsim_catalogue::observation_seed(7, k);
    let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
    run.set_recording(Recording::only(&[OccurrenceType::Decided, OccurrenceType::MuMoved]));
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(3600)).unwrap());
    run.clear_statistics();
    occurrences.extend(run.advance_to(until).unwrap());
    let names = model.decision_names();
    made(&occurrences, &run.take_decisions()).iter().map(|made| names.words(made)).collect()
}

fn time(text: &str) -> SimTime {
    crabsim::time::parse_time(text).unwrap()
}

#[test]
fn an_agent_reads_why_an_mu_went_where_it_went_as_the_run_made_it() {
    let setup = Setup::agent("decisions-an-mu");
    let run = ran(&setup, &split());
    let expected = independently(&split(), 2, SimTime::from_secs(5 * 3600));
    // A tote decided after the warm-up, by the second line or the third.
    let tote = expected.iter().find(|words| words.class == "Tote" && words.time > SimTime::from_secs(2 * 3600) && words.object == "Split").unwrap();
    let output = setup.ok("get_decisions", json!({ "run": run, "observation": 2, "mu": tote.mu }));
    assert_eq!(output["observation"], 2);
    let decisions = output["decisions"].as_array().unwrap();
    let theirs: Vec<&crabsim_model::DecisionWords> = expected.iter().filter(|words| words.mu == tote.mu).collect();
    assert_eq!(decisions.len(), theirs.len(), "{output}");
    for (given, made) in decisions.iter().zip(&theirs) {
        assert_eq!(time(given["time"].as_str().unwrap()), made.time);
        assert_eq!(given["object"], made.object.as_str());
        assert_eq!(given["by"], made.by);
        assert_eq!(given["answer"], made.answer.as_str());
        assert_eq!(given.get("read").cloned().unwrap_or(json!([])), json!(made.read));
        assert_eq!(given["went_to"].as_str(), made.went_to.as_deref());
        assert_eq!(given["line"].as_u64(), made.line.as_ref().map(|(number, _)| *number as u64));
    }
    // The Split's decision names the line that held and what it read since the warm-up.
    let at_split = decisions.iter().find(|given| given["object"] == "Split").unwrap();
    assert!(at_split["line_text"].as_str().unwrap().contains("then smallest"), "{at_split}");
    assert!(at_split["read"][1].as_str().unwrap().starts_with("line 2: Line A.working_share since start = "), "{at_split}");
    // Line A or B's own: the MU's process time, if Line A took it, and each object's own strategy
    // passing it on, the Source's to the Split included.
    assert!(decisions.iter().all(|given| given["object"] == "Split" || given["by"] == "process_time" || given["by"] == "strategy"));
    let from_source = &decisions[0];
    assert_eq!((from_source["object"].as_str(), from_source["by"].as_str()), (Some("Totes"), Some("strategy")), "{from_source}");
    assert_eq!(from_source["answer"], "round robin: offered to Split, which took it");
    // It stops once the MU has left, after the chunk of events that saw it leave.
    let left = format!("MU {} left the run at ", tote.mu);
    assert!(output["notes"].to_string().contains(&left), "{output}");
}

#[test]
fn decisions_are_read_by_object_and_time_the_latest_up_to_a_limit() {
    let setup = Setup::agent("decisions-by-object");
    let run = ran(&setup, &split());
    let expected = independently(&split(), 1, SimTime::from_secs(3 * 3600));
    let by_line_a: Vec<&crabsim_model::DecisionWords> =
        expected.iter().filter(|words| words.object == "Line A" && words.time >= SimTime::from_secs(2 * 3600) && words.time <= SimTime::from_secs(3 * 3600)).collect();
    assert!(by_line_a.len() > 5);
    let output = setup.ok("get_decisions", json!({ "run": run, "object": "Line A", "from": "2h", "to": "3:00:00", "limit": 5 }));
    let decisions = output["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 5);
    assert_eq!(output["earlier"], by_line_a.len() as u64 - 5);
    assert_eq!(output["ran_to"], "03:00:00");
    for (given, made) in decisions.iter().zip(&by_line_a[by_line_a.len() - 5..]) {
        assert_eq!((given["mu"].as_u64().unwrap(), given["answer"].as_str().unwrap()), (made.mu as u64, made.answer.as_str()));
        assert_eq!(given["by"], made.by);
        assert_eq!(given["went_to"].as_str(), made.went_to.as_deref());
        if made.by == "process_time" {
            assert!(given.get("went_to").is_none(), "a process time sends the MU nowhere");
        }
    }
}

#[test]
fn a_deterministic_run_is_read_again_without_randomness() {
    let setup = Setup::agent("decisions-deterministic");
    setup.folder.write("split.json", &split());
    let run = setup.start(json!({ "model": "split.json", "seed": 7, "length": "4h", "warm_up": "1h", "deterministic": true }));
    assert_eq!(setup.finished(&run)["state"], "done");
    let output = setup.ok("get_decisions", json!({ "run": run, "object": "Split", "to": "3h", "limit": 50 }));
    let expected = independently_as(&split(), 1, SimTime::from_secs(3 * 3600), true);
    let at_split: Vec<&crabsim_model::DecisionWords> = expected.iter().filter(|words| words.object == "Split").collect();
    let given: Vec<(u64, String)> = output["decisions"].as_array().unwrap().iter().map(|given| (given["mu"].as_u64().unwrap(), given["read"].to_string())).collect();
    let made: Vec<(u64, String)> = at_split[at_split.len() - 50..].iter().map(|words| (words.mu as u64, json!(words.read).to_string())).collect();
    assert_eq!(given, made);
}

#[test]
fn a_model_deciding_nothing_says_so_and_what_cant_be_read_is_refused() {
    let setup = Setup::agent("decisions-refused");
    setup.folder.write("small.json", common::SMALL);
    let run = setup.start(json!({ "model": "small.json", "length": "1h", "observations": 1 }));
    setup.finished(&run);
    let output = setup.ok("get_decisions", json!({ "run": run, "mu": 999_999 }));
    assert_eq!(output["decisions"], json!([]));
    let notes = output["notes"].to_string();
    assert!(notes.contains("MU 999999 wasn't in the run"), "{notes}");
    assert!(notes.contains("Nothing asked for was decided"), "{notes}");

    let refused = |input: Value, kind: &str, says: &str| {
        let error = setup.err("get_decisions", input.clone());
        assert_eq!(error["kind"], kind, "{input}: {error}");
        assert!(error["message"].as_str().unwrap().contains(says), "{input}: {error}");
    };
    refused(json!({ "run": "run-99" }), "not_found", "no run `run-99`");
    refused(json!({ "run": run, "observation": 2 }), "invalid_input", "observations 1 to 1");
    refused(json!({ "run": run, "observation": 0 }), "invalid_input", "observations 1 to 1");
    refused(json!({ "run": run, "limit": 0 }), "invalid_input", "`limit` is 1 to 200");
    refused(json!({ "run": run, "limit": 201 }), "invalid_input", "`limit` is 1 to 200");
    refused(json!({ "run": run, "from": "soon" }), "invalid_input", "`from` isn't a time");
    refused(json!({ "run": run, "object": "Nowhere" }), "not_found", "no instance called `Nowhere`");
}
