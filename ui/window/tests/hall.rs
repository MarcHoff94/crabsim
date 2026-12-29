//! The hall in the window, through the workspace as the window asks (ADR 0046, spec issue 416,
//! L6): setting it in the Layout panel, dragging its pillars and areas on the canvas, and which
//! objects don't fit in it, also while they are dragged.

#[path = "common/desk.rs"]
mod desk;

use crabsim_model::hall::PillarPlace;
use crabsim_model::layout::Point as PlanPoint;
use crabsim_model::{load, Hall, LayoutUse};
use crabsim_window::hall::{self, Drawn, Item, NewPillars, OutOfPlace};
use crabsim_window::layouts::{Layouts, Moving, Naming, Whole};
use crabsim_window::view::{Point, Rect, ViewState};
use desk::Desk;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Half a pixel of a usual view, in metres.
const NEAR: f64 = 0.1;

/// Time enough to judge every object.
const WHOLE: Duration = Duration::from_secs(60);

fn at(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn in_plan(x: f64, y: f64) -> PlanPoint {
    PlanPoint { x, y }
}

fn hall_of(layouts: &Layouts) -> &Hall {
    layouts.hall().unwrap().0
}

fn drawn<'a>(desk: &'a Desk, view: &'a ViewState, generation: u64) -> Drawn<'a> {
    Drawn { model: desk.workspace.model(), description: desk.workspace.description(), objects: view.objects(), generation, can_be_judged: true }
}

/// The hall of the tests as the panel sets it: 72 by 48 m, a pillar of 0.5 m every 12 m, and an
/// aisle, in a layout the open model stands in.
fn with_a_hall(desk: &mut Desk) {
    desk.until("the list", |layouts| layouts.listed().is_some());
    desk.layouts.naming = Some(Naming { copy_of: None, typed: "hall 3".to_string() });
    let made = desk.layouts.name_it().unwrap();
    desk.make(made).unwrap();
    desk.workspace.use_layout(Some(&LayoutUse::new("hall 3")), false).unwrap();
    desk.until("the model stands in it", |layouts| layouts.model_use().is_some());
    assert_eq!(desk.layouts.alone(), None, "put under the model, it shows there");
    desk.until("the layout", |layouts| layouts.hall().is_some());
    desk.layouts.edit_hall(|hall| hall.outline = hall::corners_of(Rect { min: at(0.0, 0.0), max: at(72.0, 48.0) }));
    let room = hall::around(hall_of(&desk.layouts).outline.iter().copied()).unwrap();
    let pillars = NewPillars { size: [0.5; 2], every: [12.0; 2] }.made(room, in_plan(0.0, 0.0)).unwrap();
    let change = desk.layouts.add_to_hall(|hall| {
        hall.pillars.push(pillars);
        Item::Pillars(0)
    });
    assert_eq!(desk.layouts.chosen(), Some(Item::Pillars(0)), "what is added is chosen");
    desk.make(change.unwrap()).unwrap();
    let change = desk.layouts.add_to_hall(|hall| {
        hall.keep_clear.push(hall::new_area(hall, in_plan(36.0, 32.0)));
        Item::Area(0)
    });
    desk.make(change.unwrap()).unwrap();
    settled(desk);
}

/// Until the file is read as it was saved.
fn settled(desk: &mut Desk) {
    for _ in 0..20 {
        desk.frame();
    }
    let shown = hall_of(&desk.layouts).clone();
    let saved = crabsim_model::load_layout(&std::fs::read_to_string(desk.folder.join("models/layouts/hall 3.json")).unwrap()).unwrap().hall;
    assert_eq!(shown, saved);
}

#[test]
fn a_hall_is_typed_and_its_pillars_fill_it() {
    let mut desk = Desk::new("typed-hall");
    with_a_hall(&mut desk);
    assert_eq!(
        desk.file("layouts/hall 3.json")["hall"],
        json!({
            "outline": [[0.0, 0.0], [72.0, 0.0], [72.0, 48.0], [0.0, 48.0]],
            "pillars": [{ "size": [0.5, 0.5], "every": [12.0, 12.0], "from": [12.0, 12.0], "to": [60.0, 36.0] }],
            "keep_clear": [{ "name": "Area 1", "area": [[31.0, 30.0], [41.0, 30.0], [41.0, 34.0], [31.0, 34.0]] }]
        })
    );
    assert_eq!(hall::summary(hall_of(&desk.layouts)).unwrap(), "72 \u{d7} 48 m, 15 pillars, 1 area kept clear");
    assert_eq!(hall::words(hall_of(&desk.layouts), Item::Pillars(0)), "15 pillars every 12 \u{d7} 12 m");
    assert_eq!(hall::words(hall_of(&desk.layouts), Item::Area(0)), "Area 1, 10 \u{d7} 4 m");
    // Only what changed is sent, and taking a part away too.
    desk.layouts.edit_hall(|hall| hall.clearance = 0.5);
    let change = desk.layouts.save().unwrap();
    assert_eq!(change.input["hall"], json!({ "clearance": 0.5 }));
    assert!(change.input.get("drawings").is_none());
    desk.make(change).unwrap();
    desk.layouts.edit_hall(|hall| (hall.clearance, hall.outline) = (0.0, Vec::new()));
    let change = desk.layouts.save().unwrap();
    assert_eq!(change.input["hall"], json!({ "clearance": 0, "outline": [] }));
    desk.make(change).unwrap();
    settled(&mut desk);
    assert!(desk.longest < Duration::from_millis(200), "no frame waits for a file: {:?}", desk.longest);
}

#[test]
fn new_pillars_say_what_is_missing_and_never_stand_in_each_other() {
    let room = Rect { min: at(-10.0, 0.0), max: at(62.0, 48.0) };
    let made = |size: [f64; 2], every: [f64; 2]| NewPillars { size, every }.made(room, in_plan(3.0, 4.0));
    assert!(made([0.0; 2], [12.0; 2]).unwrap_err().contains("size"));
    assert!(made([0.5, 0.0], [12.0; 2]).unwrap_err().contains("size"));
    assert!(made([0.5; 2], [12.0, 0.0]).unwrap_err().contains("both ways"));
    assert!(made([0.5; 2], [0.4, 12.0]).unwrap_err().contains("in each other"));
    assert!(made([0.01; 2], [0.02; 2]).unwrap_err().contains("10,000"));
    assert_eq!(made([0.5; 2], [0.0; 2]).unwrap().place, PillarPlace::At(in_plan(3.0, 4.0)), "no distance is a single one");
    let grid = |every: f64| {
        let pillars = made([0.5; 2], [every; 2]).unwrap();
        (hall::first(&pillars), pillars.counts())
    };
    assert_eq!(grid(12.0), (in_plan(2.0, 12.0), (5, 3)), "none on a wall");
    assert_eq!(grid(100.0), (in_plan(26.0, 24.0), (1, 1)), "one in the middle of a hall smaller than the distance");
}

#[test]
fn pillars_and_areas_are_dragged_like_objects() {
    let mut desk = Desk::new("dragged-hall");
    with_a_hall(&mut desk);
    assert!(!desk.layouts.hall_is_held(), "an object on a pillar can be pressed");
    desk.layouts.move_on_canvas(Some(Moving::Hall));
    // The layout stands turned a quarter and 100 m to the right under the model.
    let stands = LayoutUse { position: in_plan(100.0, 0.0), rotation_degrees: 90.0, ..LayoutUse::new("hall 3") };
    desk.workspace.use_layout(Some(&stands), false).unwrap();
    desk.until("it stands turned", |layouts| layouts.model_use().is_some_and(|use_| use_.rotation_degrees == 90.0));
    let on_canvas = |x: f64, y: f64| {
        let point = stands.in_model(in_plan(x, y));
        at(point.x, point.y)
    };
    // Any pillar of a grid moves it whole, on whole centimetres.
    let pressed = on_canvas(24.1, 36.1);
    assert_eq!(desk.layouts.under(pressed, NEAR), Some(Item::Pillars(0)));
    desk.layouts.press(pressed, NEAR);
    assert!(desk.layouts.holds());
    desk.layouts.drag(on_canvas(27.0, 36.0));
    let to = on_canvas(26.6, 37.60001);
    desk.layouts.drag(to);
    assert_eq!(hall::first(&hall_of(&desk.layouts).pillars[0]), in_plan(14.5, 13.5), "it follows the pointer however it is turned");
    let change = desk.layouts.let_go().unwrap();
    assert_eq!(change.input["hall"], json!({ "pillars": [{ "size": [0.5, 0.5], "every": [12.0, 12.0], "from": [14.5, 13.5], "to": [62.5, 37.5] }] }));
    desk.make(change).unwrap();
    settled(&mut desk);
    // An area by any point inside it. A pillar on it goes first.
    assert_eq!(desk.layouts.under(on_canvas(40.0, 33.0), NEAR), Some(Item::Area(0)));
    desk.layouts.press(on_canvas(40.0, 33.0), NEAR);
    assert_eq!(desk.layouts.chosen(), Some(Item::Area(0)));
    assert!(desk.layouts.let_go().is_none(), "a press alone changes nothing");
    desk.layouts.press(on_canvas(40.0, 33.0), NEAR);
    desk.layouts.drag(on_canvas(30.0, 13.0));
    let change = desk.layouts.let_go().unwrap();
    desk.make(change).unwrap();
    settled(&mut desk);
    assert_eq!(hall::place(hall_of(&desk.layouts), Item::Area(0)), Some(in_plan(21.0, 10.0)));
    assert_eq!(desk.layouts.under(on_canvas(26.6, 13.6), NEAR), Some(Item::Pillars(0)));
    // Beside everything lets go of what was chosen.
    desk.layouts.press(on_canvas(1.0, 1.0), NEAR);
    assert_eq!((desk.layouts.chosen(), desk.layouts.holds()), (None, false));
    // Undo takes the last of them back, and Remove takes the chosen one out.
    let undo = desk.layouts.step(true, 1).unwrap();
    desk.make(undo).unwrap();
    desk.until("undone", |layouts| hall::place(hall_of(layouts), Item::Area(0)) == Some(in_plan(31.0, 30.0)));
    desk.layouts.choose(Some(Item::Pillars(0)));
    let change = desk.layouts.remove_chosen().unwrap();
    assert_eq!(change.input["hall"], json!({ "pillars": [] }));
    desk.make(change).unwrap();
    settled(&mut desk);
    assert_eq!(desk.layouts.chosen(), None);
    assert!(desk.layouts.remove_chosen().is_none());
}

#[test]
fn a_layout_shown_alone_is_dragged_without_asking_for_it_first() {
    let mut desk = Desk::new("alone-hall");
    with_a_hall(&mut desk);
    desk.layouts.naming = Some(Naming { copy_of: Some("hall 3".to_string()), typed: "hall 4".to_string() });
    let copy = desk.layouts.name_it().unwrap();
    desk.make(copy).unwrap();
    assert_eq!(desk.layouts.alone(), Some("hall 4"));
    desk.until("it is read", |layouts| layouts.hall().is_some());
    assert!(desk.layouts.hall_is_held());
    desk.layouts.press(at(12.0, 12.0), NEAR);
    desk.layouts.drag(at(13.0, 12.0));
    assert_eq!(hall::first(&hall_of(&desk.layouts).pillars[0]), in_plan(13.0, 12.0));
    assert!(desk.layouts.let_go().is_some());
    // A drawing or the layout being moved goes first.
    desk.layouts.move_on_canvas(Some(Moving::Drawing("x.dxf".to_string())));
    assert!(!desk.layouts.hall_is_held());
}

#[test]
fn a_file_changed_during_a_drag_waits_for_it_and_a_choice_that_is_gone_is_dropped() {
    let mut desk = Desk::new("beside-hall");
    with_a_hall(&mut desk);
    desk.layouts.move_on_canvas(Some(Moving::Hall));
    desk.layouts.press(at(36.0, 31.0), NEAR);
    desk.layouts.drag(at(37.0, 31.0));
    // Someone else takes the area away.
    let path = desk.folder.join("models/layouts/hall 3.json");
    let mut file = desk.file("layouts/hall 3.json");
    file["hall"].as_object_mut().unwrap().remove("keep_clear");
    std::fs::write(path, file.to_string()).unwrap();
    for _ in 0..30 {
        desk.frame();
    }
    assert_eq!(hall::place(hall_of(&desk.layouts), Item::Area(0)), Some(in_plan(32.0, 30.0)), "what is dragged stays in the hand");
    // Let go without a new place, the file shows, and the area is no longer chosen.
    desk.layouts.drag(at(36.0, 31.0));
    let change = desk.layouts.let_go();
    assert!(change.is_none(), "{change:?}");
    desk.until("the file is read again", |layouts| hall_of(layouts).keep_clear.is_empty());
    assert_eq!(desk.layouts.chosen(), None);
}

#[test]
fn the_canvas_shows_the_whole_hall_when_asked() {
    let mut desk = Desk::new("whole-hall");
    with_a_hall(&mut desk);
    let whole = desk.layouts.extent(Some(&Whole::Hall)).unwrap();
    assert_eq!((whole.min, whole.max), (at(0.0, 0.0), at(72.0, 48.0)));
    assert_eq!(desk.layouts.extent(None).unwrap().max, at(72.0, 48.0));
    desk.layouts.show_whole(Whole::Hall);
    assert_eq!(desk.layouts.take_show_whole().unwrap().max, at(72.0, 48.0));
    assert!(desk.layouts.take_show_whole().is_none(), "once");
}

#[test]
fn an_object_is_judged_where_it_is_dragged() {
    let mut desk = Desk::new("judged-hall");
    with_a_hall(&mut desk);
    let mut view = ViewState::new(desk.workspace.description());
    let mut judged = OutOfPlace::default();
    desk.workspace.apply_pending();
    assert!(judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE));
    assert!(!judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE), "nothing is judged again while nothing changes");
    // Onto the pillar at 12, 12, and out through the wall.
    let ids = |judged: &OutOfPlace| judged.ids().collect::<Vec<_>>();
    view.move_object(0, at(12.0, 12.0));
    assert!(judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE));
    assert_eq!(ids(&judged), [0]);
    let why = judged.why(desk.workspace.model(), 0);
    assert!(why.len() == 1 && why[0].contains("12, 12"), "{why:?}");
    // A frame with no time left judges one of the two moved, and the next frame the other.
    view.move_object(0, at(24.0, 12.0));
    view.move_object(1, at(36.0, 12.0));
    judged.follow(drawn(&desk, &view, 1), &desk.layouts, Duration::ZERO);
    assert!(judged.unfinished());
    assert_eq!(ids(&judged), [0]);
    judged.follow(drawn(&desk, &view, 1), &desk.layouts, Duration::ZERO);
    assert!(!judged.unfinished());
    assert_eq!(ids(&judged), [0, 1]);
    view.move_object(1, at(15.0, 5.0));
    view.move_object(0, at(0.0, 20.0));
    judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE);
    assert!(judged.why(desk.workspace.model(), 0)[0].contains("out of the hall"));
    // Saved there, Validate says the same.
    let name = desk.workspace.model().instances[0].name.clone();
    desk.workspace.move_instance(&name, crabsim::Position { x: 0.0, y: 20.0, z: 0.0 }, false).unwrap();
    desk.frame();
    desk.workspace.apply_pending();
    let while_dragged = judged.why(desk.workspace.model(), 0);
    judged.follow(drawn(&desk, &view, 2), &desk.layouts, WHOLE);
    assert_eq!(judged.why(desk.workspace.model(), 0), while_dragged);
    let (hall, stands) = desk.layouts.models_hall().unwrap();
    let told: Vec<String> = desk.workspace.model().misfits(stands, hall).iter().map(|misfit| desk.workspace.model().misfit_warning(misfit, stands, hall).message).collect();
    assert_eq!(told, while_dragged);
    // Dragging the hall is judged too, and a model with problems isn't.
    desk.layouts.edit_hall(|hall| hall.outline = hall::corners_of(Rect { min: at(-20.0, 0.0), max: at(52.0, 48.0) }));
    assert!(judged.follow(drawn(&desk, &view, 2), &desk.layouts, WHOLE));
    assert_eq!(ids(&judged), [0; 0]);
    desk.layouts.edit_hall(|hall| hall.outline = hall::corners_of(Rect { min: at(8.0, 0.0), max: at(52.0, 48.0) }));
    judged.follow(drawn(&desk, &view, 2), &desk.layouts, WHOLE);
    assert_eq!(ids(&judged).len(), 1);
    desk.layouts.edit_hall(|hall| hall.clearance = 0.1);
    judged.follow(Drawn { can_be_judged: false, ..drawn(&desk, &view, 2) }, &desk.layouts, WHOLE);
    assert_eq!(ids(&judged), [0; 0]);
}

/// A conveyor is judged
/// along its path, although its position is its entry and not its middle.
#[test]
fn a_conveyor_is_judged_where_it_lies() {
    let conveyor = |name: &str, x: f64, y: f64, rotation: f64| json!({ "name": name, "class": "Conveyor", "position": { "x": x, "y": y }, "attributes": { "path": [{ "straight": 6 }], "dimensions": { "length": 6, "width": 0.6, "height": 0.5, "rotation_degrees": rotation } } });
    let file = json!({ "format_version": 5, "instances": [conveyor("Over one", 7.0, 12.0, 0.0), conveyor("Beside it", 12.6, 12.0, 0.0), conveyor("Turned", 24.0, 17.0, 270.0)] });
    let mut desk = Desk::of("conveyor-hall", &file.to_string());
    with_a_hall(&mut desk);
    desk.workspace.apply_pending();
    let mut view = ViewState::new(desk.workspace.description());
    view.set_shapes(desk.workspace.shapes());
    let mut judged = OutOfPlace::default();
    judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE);
    assert_eq!(judged.ids().collect::<Vec<_>>(), [0, 2]);
    // Dragged 2 m to the left, the second lies over the pillar.
    let centre = view.objects()[1].centre;
    view.move_object(1, at(centre.x - 2.0, centre.y));
    judged.follow(drawn(&desk, &view, 1), &desk.layouts, WHOLE);
    assert_eq!(judged.ids().collect::<Vec<_>>(), [0, 1, 2]);
}

#[test]
fn an_areas_name_is_its_own_and_not_empty() {
    let mut hall = Hall::default();
    hall.keep_clear.push(hall::new_area(&hall, in_plan(0.0, 0.0)));
    hall.keep_clear.push(hall::new_area(&hall, in_plan(0.0, 0.0)));
    assert_eq!(hall.keep_clear[1].name, "Area 2");
    assert!(hall::area_name_problem(&hall, 1, " ").is_some());
    assert!(hall::area_name_problem(&hall, 1, " Area 1").unwrap().contains("Area 1"));
    assert_eq!(hall::area_name_problem(&hall, 1, "Area 2"), None);
}

#[test]
fn an_area_of_any_shape_is_filled_once() {
    let twice = |a: Point, b: Point, c: Point| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let filled = |corners: &[Point]| hall::triangles(corners).iter().map(|corner| twice(corners[corner[0] as usize], corners[corner[1] as usize], corners[corner[2] as usize])).inspect(|&area| assert!(area > 0.0)).sum::<f64>() / 2.0;
    let l = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 4.0), at(4.0, 4.0), at(4.0, 10.0), at(0.0, 10.0)];
    assert_eq!(filled(&l), 64.0);
    let other_way: Vec<Point> = l.iter().rev().copied().collect();
    assert_eq!(filled(&other_way), 64.0);
    // A corner on a straight edge, and one in line with a notch.
    assert_eq!(filled(&[at(0.0, 0.0), at(5.0, 0.0), at(10.0, 0.0), at(10.0, 10.0), at(5.0, 0.5), at(0.0, 10.0)]), 52.5);
    // A comb of the most corners an area can have, which takes no noticeable time.
    let mut comb: Vec<Point> = (0..998).map(|k| at(f64::from(k), if k % 2 == 0 { 1.0 } else { 9.0 })).collect();
    comb.extend([at(997.0, 0.0), at(0.0, 0.0)]);
    let from = Instant::now();
    let area = filled(&comb);
    println!("filling 1,000 corners took {:.1} ms", from.elapsed().as_secs_f64() * 1000.0);
    assert!((area - 997.0 * 5.0).abs() < 1e-6, "{area}");
}

/// `cargo test -p crabsim-window --profile ui --test hall -- --nocapture` prints the times.
#[test]
fn a_large_model_in_a_hall_of_many_pillars_is_judged_soon() {
    let stations: Vec<Value> = (0..5_000).map(|k| json!({ "name": format!("S{k}"), "class": "Station", "position": { "x": f64::from(k % 100) * 4.0, "y": f64::from(k / 100) * 4.0 }, "attributes": { "process_time": "60" } })).collect();
    let model = load(&json!({ "format_version": 5, "instances": stations }).to_string()).unwrap();
    let stands = LayoutUse::new("hall 3");
    let single = |k: u32| json!({ "size": [0.5, 0.5], "at": [f64::from(k % 100) * 4.0 + f64::from(k % 7) * 0.5, f64::from(k / 100) * 4.0 + 0.6] });
    let file = json!({ "layout_version": 1, "hall": { "outline": [[-3, -3], [403, -3], [403, 403], [-3, 403]], "pillars": (0..10_000).map(single).collect::<Vec<_>>(), "clearance": 0.5 } });
    let hall = crabsim_model::load_layout(&file.to_string()).unwrap().hall;
    let least = |what: &mut dyn FnMut()| (0..5).map(|_| { let from = Instant::now(); what(); from.elapsed().as_secs_f64() * 1000.0 }).fold(f64::MAX, f64::min);
    let mut found = 0;
    let all = least(&mut || found = model.misfits(&stands, &hall).len());
    let mut one = hall.clone();
    hall::shift(&mut one, Item::Pillars(77), in_plan(1.0, 0.0));
    let saved = least(&mut || drop(hall::changes(&one, &hall)));
    let pressed = least(&mut || assert!(hall::item_under(&hall, in_plan(-2.0, -2.0), NEAR).is_none()));
    println!("5,000 objects against 10,000 pillars: {all:.1} ms, {found} don't fit; what a moved pillar saves: {saved:.1} ms; what lies under the pointer: {pressed:.2} ms");
    if !cfg!(debug_assertions) {
        // Comparing every object with every pillar closely takes 700 ms where this takes 60.
        assert!(all < 400.0 && saved < 100.0);
    }
}
