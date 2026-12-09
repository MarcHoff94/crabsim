//! The decision record in words (ADR 0030, spec issue 162's PR 6): a run of a model file asked
//! for the record, each decision worded with the model's names, the line that held as the file
//! writes it, every value read in its figure's unit, the answer and where the MU went.

use crabsim::decisions::made;
use crabsim::{OccurrenceType, Recording, SimTime};
use crabsim_model::{load, DecisionWords};
use serde_json::json;

/// Frames and totes into a Split deciding by rules, then Line A, whose process time is lines, or
/// Line B, then Shipping.
fn split() -> String {
    json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "length": 1.2 } },
            { "name": "Big frame", "parent": "Frame" },
            { "name": "Tote", "parent": "MU" }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "100", "mu_class": "Big frame" } },
            { "name": "Totes", "class": "Source", "attributes": { "interval": "50", "mu_class": "Tote" } },
            { "name": "Split", "class": "Station", "attributes": { "process_time": "0", "distribution": { "rules": [
                "when class = Frame then to Line A",
                "when Line A.mus now >= 1 or Line A.working_share last 30min > 90% then to Line B",
                "otherwise to Line A"
            ], "default": "round_robin" } } },
            { "name": "Line A", "class": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 30s"], "default": "20s" } } },
            { "name": "Line B", "class": "Station", "attributes": { "process_time": "5" } },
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

fn worded(until: u64) -> Vec<DecisionWords> {
    let model = load(&split()).unwrap();
    let mut run = model.to_description().build(0);
    run.set_recording(Recording::only(&[OccurrenceType::Decided, OccurrenceType::MuMoved]));
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(until)).unwrap());
    let names = model.decision_names();
    made(&occurrences, &run.take_decisions()).iter().map(|made| names.words(made)).collect()
}

#[test]
fn a_rules_decision_is_worded_with_the_models_names_and_its_lines() {
    let decided = worded(100);
    // At 50 s a tote finds Line A empty: neither of the first lines holds.
    let tote = decided.iter().find(|words| words.time == SimTime::from_secs(50) && words.object == "Split").unwrap();
    assert_eq!((tote.class.as_str(), tote.by, tote.step.as_deref()), ("Tote", "rules", None));
    assert_eq!(tote.line, Some((3, "otherwise to Line A".to_string())));
    assert_eq!(tote.read, vec!["line 1: class = Tote", "line 2: Line A.mus now = 0", "line 2: Line A.working_share last 30min = 0%"]);
    assert_eq!((tote.answer.as_str(), tote.went_to.as_deref()), ("to Line A", Some("Line A")));

    // At 100 s the frame goes first, as a big frame is a frame; the tote then finds Line A busy.
    let at_100: Vec<&DecisionWords> = decided.iter().filter(|words| words.time == SimTime::from_secs(100) && words.object == "Split").collect();
    let frame = at_100.iter().find(|words| words.class == "Big frame").unwrap();
    assert_eq!(frame.line, Some((1, "when class = Frame then to Line A".to_string())));
    assert_eq!(frame.read, vec!["line 1: class = Big frame"]);
    assert_eq!(frame.went_to.as_deref(), Some("Line A"));
    let tote = at_100.iter().find(|words| words.class == "Tote").unwrap();
    assert_eq!(tote.line.as_ref().map(|(number, _)| *number), Some(2));
    assert_eq!(tote.read, vec!["line 1: class = Tote", "line 2: Line A.mus now = 1"], "or stops at the first condition that holds");
    assert_eq!((tote.answer.as_str(), tote.went_to.as_deref()), ("to Line B", Some("Line B")));
}

#[test]
fn a_process_time_decision_is_worded_with_its_line_and_time() {
    let decided = worded(100);
    let at_line_a: Vec<&DecisionWords> = decided.iter().filter(|words| words.object == "Line A").collect();
    let tote = at_line_a.iter().find(|words| words.class == "Tote").unwrap();
    assert_eq!((tote.by, tote.line.as_ref(), tote.answer.as_str()), ("process_time", None, "its own process time, 00:00:20"));
    assert_eq!(tote.read, vec!["line 1: class = Tote"]);
    assert_eq!(tote.went_to, None, "a process time sends the MU nowhere");
    let frame = at_line_a.iter().find(|words| words.class == "Big frame").unwrap();
    assert_eq!((frame.line.clone(), frame.answer.as_str()), (Some((1, "when class = Frame then 30s".to_string())), "a process time of 00:00:30"));
}

/// A Split by round robin to A, working 25 s, and B, 1 s, each MU 10 s apart.
#[test]
fn a_built_in_strategys_decision_is_worded_with_the_order_offered_and_each_refusal() {
    let text = json!({
        "format_version": 3,
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Split", "class": "Station", "attributes": { "process_time": "0" } },
            { "name": "A", "class": "Station", "attributes": { "process_time": "25" } },
            { "name": "B", "class": "Station", "attributes": { "process_time": "1" } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Split", "exit": 1, "entrance": 1 },
            { "from": "Split", "to": "A", "exit": 1, "entrance": 1 },
            { "from": "Split", "to": "B", "exit": 2, "entrance": 1 },
            { "from": "A", "to": "Out", "exit": 1, "entrance": 1 },
            { "from": "B", "to": "Out", "exit": 1, "entrance": 2 }
        ]
    })
    .to_string();
    let model = load(&text).unwrap();
    let mut run = model.to_description().build(0);
    run.set_recording(Recording::only(&[OccurrenceType::Decided, OccurrenceType::MuMoved]));
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(30)).unwrap());
    let names = model.decision_names();
    let decided: Vec<DecisionWords> = made(&occurrences, &run.take_decisions()).iter().map(|made| names.words(made)).collect();

    let at_30 = decided.iter().find(|words| words.time == SimTime::from_secs(30) && words.object == "Split").unwrap();
    assert_eq!(at_30.by, "strategy");
    assert_eq!(at_30.line, None);
    assert_eq!(at_30.answer, "round robin: offered to A (full), then B, which took it");
    assert_eq!(at_30.read, ["A refused it: full"]);
    assert_eq!(at_30.went_to.as_deref(), Some("B"));
}
