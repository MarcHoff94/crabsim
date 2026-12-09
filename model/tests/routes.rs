//! Routes for one MU class (spec issue 253, PR 3): which exits an MU class can take, as far as the
//! model's rules settle it, and which depend on the run.

use crabsim_model::{ClassExit, Model, load};
use serde_json::{Value, json};

/// Frames and totes from two Sources into a Split, then Weld or Mill, then Shipping. The Split's
/// distribution is `distribution`, and Frames go through `plan`.
fn line(distribution: Value, plan: Value) -> Model {
    let text = json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "work_plan": plan } },
            { "name": "Big frame", "parent": "Frame" }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "30", "mu_class": "Big frame" } },
            { "name": "Totes", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Split", "class": "Station", "attributes": { "process_time": "0", "distribution": distribution } },
            { "name": "Weld", "class": "Station" },
            { "name": "Mill", "class": "Station" },
            { "name": "Shipping", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Split", "exit": 1, "entrance": 1 },
            { "from": "Totes", "to": "Split", "exit": 1, "entrance": 2 },
            { "from": "Split", "to": "Weld", "exit": 1, "entrance": 1 },
            { "from": "Split", "to": "Mill", "exit": 2, "entrance": 1 },
            { "from": "Weld", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Shipping", "exit": 1, "entrance": 2 }
        ]
    })
    .to_string();
    load(&text).unwrap()
}

fn index(model: &Model, name: &str) -> usize {
    model.instances.iter().position(|instance| instance.name == name).unwrap()
}

/// The Split's exits for `class` from `from`, by name, each with the lines it depends on.
fn split_exits(model: &Model, class: &str, from: &str) -> Vec<(String, Vec<String>)> {
    let exits = model.exits_for_class(class, index(model, from));
    exits[index(model, "Split")].iter().map(|ClassExit { to, depends_on_run }| (model.instances[*to].name.clone(), depends_on_run.clone())).collect()
}

fn settled(names: &[&str]) -> Vec<(String, Vec<String>)> {
    names.iter().map(|name| (name.to_string(), Vec::new())).collect()
}

#[test]
fn a_line_about_the_class_rules_exits_out() {
    let model = line(json!({ "rules": ["when class = Frame then to Weld", "otherwise to Mill"] }), json!([]));
    // A Big frame is a Frame.
    assert_eq!(split_exits(&model, "Big frame", "Frames"), settled(&["Weld"]));
    assert_eq!(split_exits(&model, "MU", "Totes"), settled(&["Mill"]));
    // From anywhere, for any class.
    assert_eq!(split_exits(&model, "MU", "Split"), settled(&["Mill"]));
    // Without rules nothing is ruled out.
    let plain = line(json!("round_robin"), json!([]));
    assert_eq!(split_exits(&plain, "Big frame", "Frames"), settled(&["Weld", "Mill"]));
}

#[test]
fn a_line_about_the_step_follows_the_source_s_work_plan() {
    let model = line(json!({ "rules": ["when step = Mill then to Mill", "otherwise to Weld"] }), json!([{ "at": "Mill" }, { "at": "Shipping" }]));
    assert_eq!(split_exits(&model, "Big frame", "Frames"), settled(&["Mill"]));
    // Totes have no plan, so no step.
    assert_eq!(split_exits(&model, "MU", "Totes"), settled(&["Weld"]));
    // From the Split itself the step isn't known: either may be taken.
    assert_eq!(split_exits(&model, "Big frame", "Split"), settled(&["Weld", "Mill"]));
}

#[test]
fn a_line_about_the_destination_is_settled_by_the_plan() {
    let model = line(json!({ "rules": ["when destination = Weld then to Weld", "otherwise to Mill"] }), json!([{ "at": "Weld" }]));
    assert_eq!(split_exits(&model, "Big frame", "Frames"), settled(&["Weld"]));
    assert_eq!(split_exits(&model, "MU", "Totes"), settled(&["Mill"]));
}

#[test]
fn a_line_about_a_figure_depends_on_the_run() {
    let figure = "when Weld.mus now >= 1 then to Mill";
    let model = line(json!({ "rules": [figure, "when class = Frame then to Weld", "otherwise to Mill"] }), json!([]));
    let exits = split_exits(&model, "Big frame", "Frames");
    // To the Mill only when the figure says so, and to Weld only when it doesn't.
    assert_eq!(exits, vec![("Weld".to_string(), vec![figure.to_string()]), ("Mill".to_string(), vec![figure.to_string()])]);
    // Totes go to the Mill either way, whatever the figure.
    assert_eq!(split_exits(&model, "MU", "Totes"), settled(&["Mill"]));
}
