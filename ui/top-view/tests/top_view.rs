//! What a view from above draws of a model, whatever the front-end: the window's own tests go
//! through the canvas, these through the crate alone, which CI builds.

use crabsim_model::layout::load_layout_what_can_be_read;
use crabsim_top_view::{distance, PlacedHall, Point, SideUse, TopView};
use serde_json::json;

fn view(file: serde_json::Value) -> TopView {
    TopView::of(&crabsim_model::load_what_can_be_read(&file.to_string()).0)
}

/// A Station feeding a bent conveyor into a cross conveyor, on to a Drain.
fn bent_line() -> TopView {
    view(json!({ "format_version": 5, "instances": [
        { "name": "Saw", "class": "Station", "position": { "x": 0, "y": 0 } },
        { "name": "Belt", "class": "Conveyor", "position": { "x": 1, "y": 0 }, "attributes": { "path": [{ "straight": 4 }, { "arc": { "radius": 1, "angle": 90 } }, { "straight": 3 }] } },
        { "name": "Cross", "class": "CrossConveyor", "position": { "x": 6, "y": 4.5 }, "attributes": { "exits": { "front": ["Out"] } } },
        { "name": "Out", "class": "Drain", "position": { "x": 10, "y": 4.5 } }
    ], "connections": [
        { "from": "Saw", "to": "Belt", "exit": 1, "entrance": 1 },
        { "from": "Belt", "to": "Cross", "exit": 1, "entrance": 1, "to_side": "right" },
        { "from": "Cross", "to": "Out", "exit": 1, "entrance": 1, "from_side": "front" }
    ] }))
}

#[test]
fn a_conveyor_is_drawn_along_its_path_and_connected_at_its_ends() {
    let view = bent_line();
    let belt = &view.objects[1];
    let ((start, _), (end, heading)) = belt.ends().expect("a conveyor has ends");
    assert!(distance(start, Point { x: 1.0, y: 0.0 }) < 0.05, "{start:?}");
    assert!(distance(end, Point { x: 6.0, y: 4.0 }) < 0.05 && (heading.abs() - 90.0).abs() < 1.0, "{end:?} heading {heading}");
    assert!(belt.corners().len() > 4, "a band with its bend, not a rectangle");
    assert!(belt.holds(Point { x: 3.0, y: 0.1 }) && !belt.holds(Point { x: 2.0, y: 3.0 }));
    assert!(!view.belt_directions().is_empty());
}

#[test]
fn a_cross_conveyors_sides_say_what_comes_in_and_goes_out() {
    let view = bent_line();
    let sides = view.objects[2].sides.as_ref().expect("a cross conveyor has sides");
    assert_eq!(sides.iter().filter(|side| matches!(side, SideUse::Entry { from: 1 })).count(), 1, "{sides:?}");
    assert_eq!(sides.iter().filter(|side| matches!(side, SideUse::Exit { to: 3, .. })).count(), 1, "{sides:?}");
    let labels: Vec<String> = view.exit_labels().into_iter().map(|(_, text)| text).collect();
    assert_eq!(labels, ["Out"], "where its exit leads, as the file lists it");
    assert_eq!(view.side_arrows().len(), 2);
    assert_eq!(view.connections.len(), 3);
}

#[test]
fn a_model_with_problems_is_drawn_and_what_has_no_place_is_given_one() {
    let view = view(json!({ "format_version": 5, "instances": [
        { "name": "In", "class": "Source" }, { "name": "Odd", "class": "Lathe" }, { "name": "Out", "class": "Drain", "position": { "x": 30, "y": 0 } }
    ], "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "In", "to": "Gone", "exit": 2, "entrance": 1 }] }));
    assert_eq!((view.objects.len(), view.connections.len()), (3, 1));
    let bounds = view.bounds();
    assert!(bounds.max.x >= 30.0 && bounds.min.x.is_finite());
    assert!(distance(view.objects[0].centre, view.objects[1].centre) > 0.5, "two without a place don't lie on each other");
}

#[test]
fn a_hall_stands_where_the_model_stands_in_its_layout() {
    let file = json!({ "layout_version": 1, "hall": { "outline": [[0, 0], [20, 0], [20, 10], [0, 10]], "pillars": [{ "size": [1, 0.5], "at": [5, 5] }], "keep_clear": [{ "name": "Aisle", "area": [[0, 0], [20, 0], [20, 2], [0, 2]] }] } });
    let layout = load_layout_what_can_be_read(&file.to_string()).0;
    let model = crabsim_model::load_what_can_be_read(&json!({ "format_version": 5, "layout": { "name": "hall", "position": { "x": 100, "y": 50 } }, "instances": [], "connections": [] }).to_string()).0;
    let hall = PlacedHall::of(&layout.hall, &model.layout.expect("the model stands in a layout"));
    assert_eq!((hall.outline.len(), hall.keep_clear[0].0.as_str()), (4, "Aisle"));
    let [corner, _, opposite, _] = hall.pillars[0];
    let shift = Point { x: opposite.x - corner.x, y: opposite.y - corner.y };
    assert!((shift.x.abs() - 1.0).abs() < 1e-9 && (shift.y.abs() - 0.5).abs() < 1e-9, "{shift:?}");
    let size = distance(hall.outline[0], hall.outline[2]);
    assert!((size - 500f64.sqrt()).abs() < 1e-9 && hall.outline[0] != Point::default(), "{:?}", hall.outline);
}
