//! Objects that take the same floor in plan: conveyors crossing, a conveyor through a Station, two
//! Stations on top of each other. Warnings, since such a model still runs.

use crabsim_model::load;
use serde_json::{Value, json};

/// A model file of these instances and connections, each connection `[from, to]`.
fn file(instances: Value, connections: &[(&str, &str)]) -> String {
    let mut exits: std::collections::HashMap<&str, usize> = Default::default();
    let mut entrances: std::collections::HashMap<&str, usize> = Default::default();
    let connections: Vec<Value> = connections
        .iter()
        .map(|&(from, to)| {
            let exit = exits.entry(from).or_default();
            *exit += 1;
            let entrance = entrances.entry(to).or_default();
            *entrance += 1;
            json!({ "from": from, "to": to, "exit": *exit, "entrance": *entrance })
        })
        .collect();
    json!({ "format_version": 3, "instances": instances, "connections": connections }).to_string()
}

/// A straight conveyor `length` long starting at `x`, `y`, heading `rotation` degrees.
fn conveyor(name: &str, x: f64, y: f64, rotation: f64, length: f64) -> Value {
    json!({ "name": name, "class": "Conveyor", "position": { "x": x, "y": y },
            "attributes": { "path": [{ "straight": length }], "dimensions": { "length": length, "width": 0.6, "height": 0.5, "rotation_degrees": rotation } } })
}

/// An object of `class` centred at `x`, `y`, with its default size.
fn object(name: &str, class: &str, x: f64, y: f64) -> Value {
    json!({ "name": name, "class": class, "position": { "x": x, "y": y } })
}

/// The warnings about overlaps, as pointer and message.
fn overlaps(text: &str) -> Vec<String> {
    let model = load(text).unwrap_or_else(|problems| panic!("{problems:#?}"));
    model.warnings().iter().filter(|w| w.message.contains(" around (")).map(|w| format!("{}: {}", w.pointer, w.message)).collect()
}

#[test]
fn two_conveyors_crossing_without_a_connection_are_a_warning_naming_both_and_where() {
    // A runs along the x axis from 0 to 10, B up the y axis at x = 5 from -5 to 5.
    let text = file(json!([conveyor("A", 0.0, 0.0, 0.0, 10.0), conveyor("B", 5.0, -5.0, 90.0, 10.0)]), &[]);
    assert_eq!(
        overlaps(&text),
        ["/instances/0: it crosses conveyor `B` in plan around (5, 0) m, and they aren't connected, so they would run into each other: move one of them"]
    );
    // Moved apart, nothing.
    let apart = file(json!([conveyor("A", 0.0, 0.0, 0.0, 10.0), conveyor("B", 12.0, -5.0, 90.0, 10.0)]), &[]);
    assert!(overlaps(&apart).is_empty(), "{:#?}", overlaps(&apart));
}

#[test]
fn a_conveyor_passing_under_another_says_their_heights_differ() {
    // The seat line trial: a return sunk below the floor to pass under the mainline, which the
    // top view still shows crossing.
    let mut under = conveyor("Return", 5.0, -5.0, 90.0, 10.0);
    under["position"]["z"] = json!(-0.6);
    let text = file(json!([conveyor("Main", 0.0, 0.0, 0.0, 10.0), under]), &[]);
    let found = overlaps(&text);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].contains("it crosses conveyor `Return` in plan around (5, 0) m. It is at a height of 0 m there and `Return` at -0.6 m, so one may pass under the other, but the top view shows them taking the same floor"),
        "{found:#?}"
    );
}

#[test]
fn a_conveyor_through_a_station_it_isnt_connected_to_is_a_warning() {
    // A Station is 2 by 1.5 m by default, here around (5, 0) on the belt's way.
    let text = file(json!([object("In", "Source", -0.5, 0.0), conveyor("Belt", 0.0, 0.0, 0.0, 10.0), object("Press", "Station", 5.0, 0.0)]), &[("In", "Belt")]);
    assert_eq!(
        overlaps(&text),
        ["/instances/1: it runs through `Press` around (5, 0) m, and they aren't connected, so they would run into each other: move one of them"]
    );
}

#[test]
fn objects_connected_end_to_end_may_touch_and_meet() {
    // Source, conveyor, Station, conveyor, conveyor, Drain along the x axis, each touching the next.
    let line = |feed_length: f64| {
        file(
            json!([
                object("In", "Source", -2.0, 0.0),
                conveyor("Feed", -1.5, 0.0, 0.0, feed_length),
                object("Mill", "Station", 2.5, 0.0),
                conveyor("Away", 3.5, 0.0, 0.0, 3.0),
                conveyor("Next", 6.5, 0.0, 0.0, 2.0),
                object("Out", "Drain", 9.0, 0.0),
            ]),
            &[("In", "Feed"), ("Feed", "Mill"), ("Mill", "Away"), ("Away", "Next"), ("Next", "Out")],
        )
    };
    assert!(overlaps(&line(3.0)).is_empty(), "{:#?}", overlaps(&line(3.0)));
    // A conveyor reaching on into the Station it feeds, to its centre, still meets it.
    assert!(overlaps(&line(4.0)).is_empty(), "{:#?}", overlaps(&line(4.0)));
    // But one running on through it and out of the far side goes further than where they meet.
    let through = overlaps(&line(10.0));
    assert!(through.iter().any(|w| w.starts_with("/instances/1: it runs through `Mill` around") && w.contains("further than where they're connected")), "{through:#?}");
}

#[test]
fn connected_objects_overlap_only_when_one_is_over_the_others_centre() {
    let pair = |x: f64| file(json!([object("A", "Station", 0.0, 0.0), object("B", "Station", x, 0.0), object("Out", "Drain", 6.0, 0.0)]), &[("A", "B"), ("B", "Out")]);
    // Two 2 m long Stations 1.5 m apart overlap by half a metre, which a connected pair may.
    assert!(overlaps(&pair(1.5)).is_empty(), "{:#?}", overlaps(&pair(1.5)));
    let on_top = overlaps(&pair(0.5));
    assert_eq!(on_top.len(), 1, "{on_top:#?}");
    assert!(on_top[0].starts_with("/instances/0: it overlaps `B` around (0.5, 0) m, further than where they're connected"), "{on_top:#?}");
}

#[test]
fn objects_without_a_place_are_left_to_the_view() {
    let text = file(json!([{ "name": "A", "class": "Station" }, { "name": "B", "class": "Station" }]), &[]);
    assert!(overlaps(&text).is_empty());
}

#[test]
fn many_objects_are_checked_quickly() {
    // 6,000 objects: 1,500 lines of a Source, a conveyor, a Station and a Drain, side by side,
    // and one conveyor laid across all of them.
    let mut instances = Vec::new();
    let mut connections = Vec::new();
    let names: Vec<[String; 4]> = (0..1500).map(|i| [format!("In {i}"), format!("Belt {i}"), format!("Mill {i}"), format!("Out {i}")]).collect();
    for (i, [source, belt, mill, drain]) in names.iter().enumerate() {
        let y = i as f64 * 3.0;
        instances.extend([object(source, "Source", -0.5, y), conveyor(belt, 0.0, y, 0.0, 4.0), object(mill, "Station", 5.0, y), object(drain, "Drain", 6.5, y)]);
        connections.extend([(source.as_str(), belt.as_str()), (belt.as_str(), mill.as_str()), (mill.as_str(), drain.as_str())]);
    }
    instances.push(conveyor("Across", 2.0, -2.0, 90.0, 5.5));
    let text = file(Value::Array(instances), &connections);
    let model = load(&text).unwrap();
    let started = std::time::Instant::now();
    let found: Vec<_> = model.warnings().into_iter().filter(|w| w.message.contains(" around (")).collect();
    let took = started.elapsed();
    // It crosses the first two lines' belts.
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(took < std::time::Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 2 }), "{took:?}");
}
