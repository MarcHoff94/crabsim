//! Setting an expectation from lists (spec issue 408, V3), without a window: lines people and
//! agents have written, read into fields and written back, and a large model's lists.

use crabsim::figures::Figure;
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::expect::{Check, Comparison};
use crabsim_window::expecting::{self, Fields, Said};
use crabsim_window::pick::Picking;
use crabsim_window::scenarios::Facts;
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;

/// The line in fields writes the same line again; one without fields says so, and stays text.
fn round_trip(line: &str) -> bool {
    let canonical = Check::parse(line).unwrap_or_else(|error| panic!("{line}: {error}")).text();
    match Fields::of(line) {
        Ok(fields) => {
            assert_eq!(fields.line(), Ok(canonical), "{line}");
            assert!(matches!(Said::of(line), Said::Columns { .. }), "{line}");
            true
        }
        Err(why) => {
            assert!(why.contains("written as text"), "{line}: {why}");
            assert_eq!(Said::of(line), Said::Text(line.to_string()));
            false
        }
    }
}

#[test]
fn every_example_crabsim_gives_an_agent_is_written_by_fields_or_said_to_have_none() {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-expecting-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let catalogue = Catalogue::open(for_tests::settings(&folder, Source::Cli)).unwrap();
    let examples = |kind: &str| -> Vec<String> {
        let syntax = catalogue.call("syntax", json!({ "kind": kind })).unwrap();
        syntax["examples"].as_array().unwrap().iter().map(|example| example["text"].as_str().unwrap().to_string()).collect()
    };
    let expectations = examples("expectation");
    let without: Vec<&String> = expectations.iter().filter(|line| !round_trip(line)).collect();
    assert_eq!(without, ["Weld.count = needed for 60/h, 30% Frame ± 2%"]);
    assert!(examples("entering_mu").iter().all(|line| !round_trip(line)));
    let _ = std::fs::remove_dir_all(&folder);
}

/// The forms agents wrote in the recorded trials, all of them in fields.
#[test]
fn every_line_of_the_trials_is_written_by_fields() {
    for line in [
        "Outfeed.throughput_per_hour since start = 60/h",
        "Outfeed.throughput_per_hour since start >= 48/h",
        "Finished seats.throughput_per_hour since start >= 59.9/h",
        "every Machine.availability since start > 90%",
        "every Process station.availability since start > 90%",
    ] {
        assert!(round_trip(line), "{line}");
    }
}

/// An attribute of one's own is chosen among the figures, and what stands after it fits its type
/// (ADR 0044): a unit, an order or none, the words or objects it can be.
#[test]
fn an_attribute_of_ones_own_is_set_in_fields_that_fit_its_type() {
    let model = json!({
        "format_version": 5, "enums": { "Grade": ["good", "bad"] },
        "classes": [{ "name": "Press", "parent": "Station", "attributes": { "own_attributes": {
            "tool_wear": { "type": "Share" }, "setup": { "type": "Time" }, "worn": { "type": "Bool" }, "grade": { "type": "Grade" },
            "next": { "type": "Object<Press>" }, "order": { "type": "Int" }, "note": { "type": "String", "default": "checked twice" } } } }],
        "instances": [{ "name": "Press 1", "class": "Press", "position": { "x": 0, "y": 0 } }, { "name": "Out", "class": "Drain", "position": { "x": 5, "y": 0 } }],
        "connections": [{ "from": "Press 1", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    let (model, problems) = crabsim_model::load_what_can_be_read(&model.to_string());
    assert!(problems.is_empty(), "{problems:?}");
    let offered = |subject: &str| expecting::offered(subject, &model).into_iter().map(|entry| entry.value).collect::<Vec<_>>();
    assert!(offered("Press 1").ends_with(&["tool_wear", "setup", "worn", "grade", "next", "order", "note"].map(String::from)), "{:?}", offered("Press 1"));
    assert!(offered("mean Press").ends_with(&["tool_wear", "setup", "order"].map(String::from)), "a mean only of what has one");
    assert!(!offered("Out").contains(&"tool_wear".to_string()));
    let mut fields = Fields::about("Press 1");
    for (name, comparison, value, beside, line) in [
        ("tool_wear", Comparison::AtMost, "80", "%", "Press 1.tool_wear now <= 80%"),
        ("setup", Comparison::Below, "2min", "", "Press 1.setup now < 2min"),
        ("order", Comparison::AtLeast, "3", "", "Press 1.order now >= 3"),
        ("worn", Comparison::Equal, "true", "", "Press 1.worn now = true"),
        ("grade", Comparison::NotEqual, "bad", "", "Press 1.grade now != bad"),
        ("next", Comparison::Equal, "Press 1", "", "Press 1.next now = Press 1"),
        ("note", Comparison::Equal, "checked twice", "", "Press 1.note now = checked twice"),
    ] {
        fields.choose(name, &model);
        assert!(fields.line().is_err() && fields.why_not(comparison).is_none(), "{name} waits for its value: {fields:?}");
        (fields.comparison, fields.value) = (comparison, value.to_string());
        assert_eq!(fields.unit_beside(), beside, "{name}");
        assert_eq!(fields.line().as_deref(), Ok(line));
        model.read_line(line).unwrap_or_else(|why| panic!("{line}: {why:?}"));
        // Read back, it is the same once its type is known.
        let mut again = Fields::of(line).unwrap();
        again.settle(&model);
        assert_eq!((again.line().as_deref(), again.comparisons()), (Ok(line), fields.comparisons()));
        assert_eq!(expecting::overs("Press 1", Figure::OwnAttribute, &model).len(), 1, "as it is at the end");
    }
    // Another subject without it lets go of it, and a figure takes its place whole.
    fields.choose("working_share", &model);
    assert_eq!((fields.name(), fields.value.as_str()), (Some("working_share"), ""));
    fields.choose("worn", &model);
    fields.choose_subject("Out".into(), &model);
    assert_eq!(fields.name(), None);
}

/// Opening the lists and typing into them on 3,000 objects takes a small part of a frame (17 ms),
/// and what they offer is worked out once per model rather than each time one opens.
#[test]
fn three_thousand_objects_are_offered_and_narrowed_without_a_slow_frame() {
    let instances: Vec<_> = (0..3_000).map(|at| json!({ "name": format!("Station {at}"), "class": if at % 2 == 0 { "Press" } else { "Station" }, "position": { "x": at, "y": 0 } })).collect();
    let model = json!({ "format_version": 5, "classes": [{ "name": "Press", "parent": "Station" }], "instances": instances, "connections": [] });
    let model = crabsim_model::load_what_can_be_read(&model.to_string()).0;
    let facts = Facts::worked_out(&model, Some("a hash"));
    assert!(Arc::ptr_eq(&facts.subjects(), &facts.subjects()));
    let ms = |started: Instant| started.elapsed().as_secs_f64() * 1e3;
    let least = |what: &mut dyn FnMut()| (0..5).map(|_| { let from = Instant::now(); what(); ms(from) }).fold(f64::MAX, f64::min);
    let opened = least(&mut || drop(Picking::open(facts.subjects(), "Station 2999")));
    let mut picking = Picking::open(facts.subjects(), "");
    let typed = least(&mut || { picking.narrow(""); picking.narrow("station 29"); });
    let figures = least(&mut || assert!(expecting::figures_of("every Press", &model).contains(&Figure::WorkingShare)));
    let mut fields = Fields::about("Station 2999");
    fields.choose_figure(Figure::WorkingShare, &model);
    (fields.comparison, fields.value) = (Comparison::AtLeast, "80".to_string());
    let read = least(&mut || drop(model.read_line(&fields.line().unwrap()).unwrap()));
    println!("the list opened {opened:.2} ms, a letter typed {typed:.2} ms, the figures {figures:.2} ms, the line checked {read:.2} ms");
    if !cfg!(debug_assertions) {
        assert!(opened + typed + figures + read < 8.0, "half a frame");
    }
    assert_eq!(facts.subjects()[0].value, "model");
    assert!(facts.subjects().iter().any(|entry| entry.value == "Station 2999"));
}
