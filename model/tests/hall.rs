//! A model in a layout's hall (ADR 0046, spec issue 416, PR L4): what doesn't fit in it, each a
//! warning, and the layout figures.

use crabsim_model::hall::{HallPart, HowFar, Pillars, PillarPlace};
use crabsim_model::layout::{layout_path, Point};
use crabsim_model::{load, load_layout, Hall, Layout, LayoutUse, Misfit, Model};
use serde_json::{json, Value};

/// The hall of the first battery trial's specification, with an aisle.
fn hall() -> Value {
    json!({
        "outline": [[0, 0], [72, 0], [72, 48], [0, 48]],
        "pillars": [{ "size": [0.5, 0.5], "every": [12, 12], "from": [12, 12], "to": [60, 36] }],
        "keep_clear": [{ "name": "Aisle", "area": [[0, 38], [72, 38], [72, 42], [0, 42]], "up_to": 4 }]
    })
}

fn layout(hall: Value) -> Layout {
    load_layout(&json!({ "layout_version": 1, "hall": hall }).to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn model(instances: Value) -> Model {
    let file = json!({ "format_version": 5, "layout": { "name": "hall 3" }, "instances": instances });
    load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// A Station whose middle is at `x`, `y`, turned by `rotation`.
fn station(name: &str, (x, y): (f64, f64), (length, width): (f64, f64), rotation: f64) -> Value {
    json!({ "name": name, "class": "Station", "position": { "x": x, "y": y },
            "attributes": { "dimensions": { "length": length, "width": width, "height": 2, "rotation_degrees": rotation } } })
}

/// A conveyor along this path that starts at `x`, `y` and `z`, heading `rotation`, 0.6 m wide.
fn conveyor(name: &str, (x, y, z): (f64, f64, f64), rotation: f64, path: Value) -> Value {
    json!({ "name": name, "class": "Conveyor", "position": { "x": x, "y": y, "z": z },
            "attributes": { "path": path, "max_incline": 60, "dimensions": { "length": 1, "width": 0.6, "height": 0.5, "rotation_degrees": rotation } } })
}

fn misfits(instance: Value, hall: Value) -> Vec<Misfit> {
    let model = model(json!([instance]));
    model.misfits(model.layout.as_ref().unwrap(), &layout(hall).hall)
}

#[track_caller]
fn one(misfits: &[Misfit], part: HallPart, by: HowFar, (x, y): (f64, f64)) {
    let [found] = misfits else { panic!("not one misfit: {misfits:#?}") };
    let ((HowFar::Into(is), HowFar::Into(should)) | (HowFar::Near(is), HowFar::Near(should)) | (HowFar::Across(is), HowFar::Across(should))) = (found.by, by) else {
        panic!("{found:?} isn't {by:?}")
    };
    assert_eq!(found.part, part);
    assert!((is - should).abs() < 1e-6 && (found.at.x - x).abs() < 1e-6 && (found.at.y - y).abs() < 1e-6, "{found:?} isn't {by:?} at {x}, {y}");
}

/// A project's folder of the test's own holding this layout as `hall 3`, gone with it.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(test: &str, layout: &Layout) -> Folder {
        let folder = std::env::temp_dir().join(format!("crabsim-hall-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("layouts")).unwrap();
        std::fs::write(layout_path(&folder, "hall 3"), layout.save()).unwrap();
        Folder(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The two Stations of the first battery trial's final model that stand on pillars, with two
/// that don't.
#[test]
fn stations_on_pillars_are_warnings_naming_the_pillar_and_how_deep() {
    let model = model(json!([
        station("S05A", (38.0, 7.0), (6.0, 4.5), 0.0),
        station("S05B", (38.0, 11.0), (6.0, 4.5), 0.0),
        station("S08C", (47.0, 23.0), (6.0, 4.5), 0.0),
        station("S09", (39.0, 18.0), (4.5, 3.5), 0.0),
    ]));
    let layout = layout(hall());
    let folder = Folder::new("trial", &layout);
    let warnings: Vec<String> = model.layout_warnings(&folder.0).iter().map(|warning| format!("{} {}: {}", warning.pointer, warning.name.as_deref().unwrap(), warning.message)).collect();
    assert_eq!(
        warnings,
        [
            "/instances/1 S05B: it stands 1.25 m into the pillar of `hall 3` at (36, 12) m: move it",
            "/instances/2 S08C: it stands 1.50 m into the pillar of `hall 3` at (48, 24) m: move it",
        ]
    );
    assert_eq!(model.layout_figures(Some(&layout)).out_of_place, Some(2));
}

#[test]
fn an_object_beside_a_pillar_fits_until_the_hall_keeps_a_distance() {
    // Its right side is at 11.55, 0.2 m from the pillar's.
    let beside = station("Mill", (10.55, 12.0), (2.0, 1.0), 0.0);
    assert_eq!(misfits(beside.clone(), hall()), []);
    let mut keeps = hall();
    keeps["clearance"] = json!(0.5);
    one(&misfits(beside.clone(), keeps.clone()), HallPart::Pillar { more: 0 }, HowFar::Near(0.2), (12.0, 12.0));
    // Exactly the distance to keep is far enough.
    keeps["clearance"] = json!(0.2);
    assert_eq!(misfits(beside, keeps), []);
    // Side by side with it, too.
    assert_eq!(misfits(station("Mill", (10.75, 12.0), (2.0, 1.0), 0.0), hall()), []);
}

#[test]
fn a_turned_object_is_measured_as_it_stands() {
    // A square of 2 m on its corner reaches 1.414 m along x.
    let turned = |x: f64| misfits(station("Mill", (x, 12.0), (2.0, 2.0), 45.0), hall());
    assert_eq!(turned(12.0 - 0.25 - 1.415), []);
    // Its corner is 0.1 m in the pillar, and moving it out along x is the shortest way.
    one(&turned(12.0 - 0.25 - std::f64::consts::SQRT_2 + 0.1), HallPart::Pillar { more: 0 }, HowFar::Into(0.1), (12.0, 12.0));
}

#[test]
fn a_conveyor_along_a_row_of_pillars_is_one_warning() {
    let along = conveyor("Feed", (2.0, 12.0, 0.0), 0.0, json!([{ "straight": 40 }]));
    one(&misfits(along.clone(), hall()), HallPart::Pillar { more: 2 }, HowFar::Into(0.55), (12.0, 12.0));
    let folder = Folder::new("row", &layout(hall()));
    let warnings = model(json!([along])).layout_warnings(&folder.0);
    assert_eq!(warnings[0].message, "it stands 0.55 m into the pillar of `hall 3` at (12, 12) m, and 2 more pillars are in its way: move it");
}

#[test]
fn a_bend_is_measured_along_its_curve() {
    // A quarter circle of 12 m around (0, 12) starting at (0, 0) comes past (8.485, 3.515).
    let bend = |at: [f64; 2]| {
        let pillar = json!({ "pillars": [{ "size": [0.2, 0.2], "at": at }] });
        misfits(conveyor("Bend", (0.0, 0.0, 0.0), 0.0, json!([{ "arc": { "radius": 12, "angle": 90 } }])), pillar)
    };
    assert_eq!(bend([8.485, 3.515]).len(), 1);
    assert_eq!(bend([6.0, 6.0]), [], "inside the bend, where its bounds are but it isn't");
}

#[test]
fn an_object_out_of_the_hall_is_measured_by_how_far_it_reaches() {
    one(&misfits(station("Mill", (71.5, 20.0), (2.0, 1.0), 0.0), hall()), HallPart::Walls, HowFar::Into(0.5), (72.5, 19.5));
    // Far outside, and at the wall.
    assert!(matches!(misfits(station("Mill", (100.0, 20.0), (2.0, 1.0), 0.0), hall())[..], [Misfit { by: HowFar::Into(by), .. }] if by == 29.0));
    assert_eq!(misfits(station("Mill", (71.0, 20.0), (2.0, 1.0), 0.0), hall()), []);
    let mut keeps = hall();
    keeps["clearance"] = json!(0.5);
    assert!(matches!(misfits(station("Mill", (70.8, 20.0), (2.0, 1.0), 0.0), keeps)[..], [Misfit { part: HallPart::Walls, by: HowFar::Near(by), .. }] if (by - 0.2).abs() < 1e-9));
}

#[test]
fn a_hall_with_a_corner_cut_out_is_followed_round_it() {
    // An L: 10 by 10 m without the quarter beyond (5, 5), listed clockwise.
    let l = json!({ "outline": [[0, 0], [0, 10], [5, 10], [5, 5], [10, 5], [10, 0]] });
    assert_eq!(misfits(station("Mill", (2.5, 7.5), (4.0, 4.0), 0.0), l.clone()), []);
    one(&misfits(station("Mill", (7.0, 7.0), (2.0, 2.0), 0.0), l), HallPart::Walls, HowFar::Into(3.0), (8.0, 8.0));
    // A conveyor through a notch in the wall: both its ends are inside.
    let notched = json!({ "outline": [[0, 0], [10, 0], [10, 10], [6, 10], [6, 4], [4, 4], [4, 10], [0, 10]] });
    one(&misfits(conveyor("Feed", (2.0, 8.0, 0.0), 0.0, json!([{ "straight": 6 }])), notched), HallPart::Walls, HowFar::Across(1.2), (5.0, 8.0));
}

#[test]
fn an_area_is_kept_clear_up_to_its_height() {
    one(&misfits(station("Mill", (20.0, 37.5), (2.0, 2.0), 0.0), hall()), HallPart::Area(0), HowFar::Into(0.5), (21.0, 38.5));
    let across = |z: f64| misfits(conveyor("Bridge", (20.0, 35.0, z), 90.0, json!([{ "straight": 10 }])), hall());
    one(&across(0.0), HallPart::Area(0), HowFar::Across(2.4), (20.0, 40.0));
    one(&across(3.5), HallPart::Area(0), HowFar::Across(2.4), (20.0, 40.0));
    assert_eq!(across(4.0), [], "over it");
    assert_eq!(across(-0.5), [], "under the floor");
    let mut all_the_way = hall();
    all_the_way["keep_clear"][0].as_object_mut().unwrap().remove("up_to");
    assert_eq!(misfits(conveyor("Bridge", (20.0, 35.0, 9.0), 90.0, json!([{ "straight": 10 }])), all_the_way).len(), 1);
    // One that climbs is only out of the way where it is high enough, from y = 39 on, 1 m into the aisle.
    let climbs = conveyor("Climb", (20.0, 35.0, 0.0), 90.0, json!([{ "straight": { "length": 10, "rise": 10 } }]));
    assert!(matches!(misfits(climbs, hall())[..], [Misfit { part: HallPart::Area(0), by: HowFar::Into(by), .. }] if (by - 1.0).abs() < 0.01));
    let folder = Folder::new("area", &layout(hall()));
    let warnings = model(json!([conveyor("Bridge", (20.0, 35.0, 0.0), 90.0, json!([{ "straight": 10 }]))])).layout_warnings(&folder.0);
    assert_eq!(warnings[0].message, "it crosses `Aisle`, which `hall 3` keeps clear, and takes 2.40 m² of it around (20, 40) m: move it, or take it over at 4 m or higher");
}

#[test]
fn a_low_pillar_is_passed_over() {
    let low = json!({ "pillars": [{ "size": [0.5, 0.5], "at": [5, 0], "height": 3 }] });
    let over = |z: f64| misfits(conveyor("Feed", (0.0, 0.0, z), 0.0, json!([{ "straight": 10 }])), low.clone()).len();
    assert_eq!((over(2.9), over(3.0)), (1, 0));
}

#[test]
fn a_layout_moved_and_turned_takes_its_hall_with_it() {
    let layout = layout(hall());
    let stands = LayoutUse { position: Point { x: 100.0, y: 0.0 }, rotation_degrees: 90.0, ..LayoutUse::new("hall 3") };
    // The pillar at (12, 24) in the layout is at (76, 12) in the model.
    let model = model(json!([station("On it", (76.0, 13.0), (4.0, 2.0), 90.0), station("Beside it", (80.0, 14.0), (4.0, 2.0), 90.0), { "name": "Nowhere", "class": "Station" }]));
    let found = model.misfits(&stands, &layout.hall);
    one(&found, HallPart::Pillar { more: 0 }, HowFar::Into(1.25), (76.0, 12.0));
    assert_eq!(found, model.misfits_of(0, &stands, &layout.hall));
    let there = stands.in_layout(stands.in_model(Point { x: 3.0, y: -4.0 }));
    assert!((there.x - 3.0).abs() < 1e-9 && (there.y + 4.0).abs() < 1e-9);
}

#[test]
fn a_grids_pillars_are_counted_from_its_first_to_its_last() {
    let middles = |every: (f64, f64), to: (f64, f64)| {
        let point = |(x, y): (f64, f64)| Point { x, y };
        let grid = Pillars { size: point((0.5, 0.5)), place: PillarPlace::Grid { every: point(every), from: point((12.0, 12.0)), to: point(to) }, height: None };
        grid.middles().map(|at| (at.x, at.y)).collect::<Vec<_>>()
    };
    assert_eq!(middles((12.0, 12.0), (60.0, 36.0)).len(), 15);
    assert_eq!(middles((12.0, 0.0), (36.0, 12.0)), [(12.0, 12.0), (24.0, 12.0), (36.0, 12.0)]);
    assert_eq!(middles((0.1, 12.0), (12.3, 12.0)).len(), 4, "rounding loses none");
    assert_eq!(middles((12.0, 12.0), (30.0, 12.0)).len(), 2, "none further than `to`");
}

#[test]
fn pillars_outside_the_outline_are_a_warning_on_the_layout() {
    let mut outside = hall();
    outside["pillars"][0]["to"] = json!([84, 36]);
    let warnings = layout(outside).warnings(std::path::Path::new("."));
    assert_eq!((warnings.len(), warnings[0].pointer.as_str()), (1, "/hall/pillars/0"));
    assert_eq!(warnings[0].message, "3 of these pillars are outside the hall's outline, such as the one at (84, 12) m");
    // On the wall's line is fine.
    let mut on_the_wall = hall();
    on_the_wall["pillars"][0]["from"] = json!([0, 0]);
    assert_eq!(layout(on_the_wall).warnings(std::path::Path::new(".")), []);
}

#[test]
fn the_layout_figures_are_worked_out_from_the_file() {
    let bend = json!([{ "straight": 4 }, { "arc": { "radius": 2, "angle": 90 } }, { "straight": 1 }]);
    let model = model(json!([
        station("Mill", (1.0, 1.0), (2.0, 2.0), 0.0),
        station("Lathe", (2.0, 1.5), (2.0, 1.0), 0.0),
        conveyor("Feed", (10.0, 0.0, 0.0), 0.0, bend),
        { "name": "Cross", "class": "CrossConveyor", "position": { "x": 5, "y": 5 }, "attributes": { "length": 2, "width": 1 } },
        { "name": "Nowhere", "class": "Station" },
    ]));
    let figures = model.layout_figures(None);
    // From the Mill's corner at 0, 0 (the conveyor's band reaches down to -0.3) to the band's
    // outer side at 16.3, and up to the Cross's top at 5.5.
    assert!((figures.floor_length_m - 16.3).abs() < 1e-6 && (figures.floor_width_m - 5.8).abs() < 1e-6, "{figures:?}");
    assert!((figures.floor_space_m2 - 16.3 * 5.8).abs() < 1e-6);
    assert_eq!((figures.cross_conveyors, figures.curves, figures.overlaps, figures.out_of_place), (1, 1, 1, None));
    assert_eq!(model.layout_figures(Some(&Layout::default())).out_of_place, None, "nothing is known of its hall");
    assert_eq!(model.layout_figures(Some(&layout(hall()))).out_of_place, Some(1), "the band's edge below the wall");
    assert_eq!(load(&json!({ "format_version": 5, "instances": [] }).to_string()).unwrap().layout_figures(None).floor_space_m2, 0.0);
}

/// 5,000 objects in a hall of 10,000 pillars, looked through in a moment.
#[test]
fn a_large_model_in_a_large_hall_is_checked_quickly() {
    let grid = json!({ "outline": [[-10, -10], [1200, -10], [1200, 1200], [-10, 1200]], "pillars": [{ "size": [0.5, 0.5], "every": [12, 12], "from": [0, 0], "to": [1188, 1188] }], "clearance": 0.5 });
    let stations: Vec<Value> = (0..5000).map(|n| station(&format!("S{n}"), ((n % 100) as f64 * 11.0, (n / 100) as f64 * 11.0), (4.0, 3.0), 30.0)).collect();
    let model = model(json!(stations));
    let layout: Layout = layout(grid);
    let start = std::time::Instant::now();
    let found = model.misfits(&LayoutUse::new("hall 3"), &layout.hall).len();
    let took = start.elapsed();
    println!("{found} misfits of 5,000 objects in {took:?}");
    assert!(found > 0 && took.as_secs_f64() < 2.0, "{took:?}");
}

#[test]
fn an_empty_hall_has_nothing_out_of_place() {
    let model = model(json!([station("Mill", (1.0, 1.0), (2.0, 2.0), 0.0)]));
    assert_eq!(model.misfits(&LayoutUse::new("hall 3"), &Hall::default()), []);
}

#[test]
fn pillars_one_by_one_are_what_a_grid_of_them_is() {
    // Stations and conveyors at odd angles over, beside and far from the pillars.
    let instances: Vec<Value> = (0..60)
        .map(|k| {
            let (x, y, turn) = (f64::from(k * 7 % 61), f64::from(k * 11 % 43), f64::from(k * 23 % 90));
            match k % 3 {
                0 => conveyor(&format!("C{k}"), (x, y, 0.0), turn, json!([{ "straight": 4 }, { "arc": { "radius": 2, "angle": 90 } }, { "straight": 3 }])),
                _ => station(&format!("S{k}"), (x, y), (3.0, 1.5), turn),
            }
        })
        .collect();
    let model = model(json!(instances));
    let found = |pillars: Value| model.misfits(model.layout.as_ref().unwrap(), &layout(json!({ "pillars": pillars, "clearance": 0.4 })).hall);
    let grid = found(json!([{ "size": [0.5, 0.3], "every": [6, 6], "from": [6, 6], "to": [54, 36] }]));
    let single: Vec<Value> = (1..=6).flat_map(|row| (1..=9).map(move |column| json!({ "size": [0.5, 0.3], "at": [column * 6, row * 6] }))).collect();
    assert!(grid.len() > 10 && grid.len() < 60, "{} of 60", grid.len());
    assert_eq!(found(json!(single)), grid);
}
