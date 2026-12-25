//! `draw_model` through the catalogue (ADR 0046, spec issue 416, PR L5): the picture agents look
//! at before they show an arrangement. What is where is `crabsim-top-view`'s, which has tests of
//! its own; these look at the pixels.

mod common;

use common::Setup;
use crabsim_catalogue::{image_bytes, take_image};
use serde_json::{json, Value};

/// An image, and how to find a place on the floor in it.
struct Image {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    said: Value,
}

impl Image {
    fn of(setup: &Setup, input: Value) -> Image {
        let mut said = setup.ok("draw_model", input);
        let png = image_bytes(&take_image(&mut said).expect("an image"));
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((json!(info.width), json!(info.height)), (said["width"].clone(), said["height"].clone()));
        Image { width: info.width as usize, height: info.height as usize, pixels, said }
    }

    /// The colour at a place on the floor.
    fn at(&self, x: f64, y: f64) -> [u8; 3] {
        let number = |value: &Value| value.as_f64().unwrap();
        // The ruler's room is left and below; the image's rounding is under a pixel.
        let scale = number(&self.said["pixels_per_metre"]);
        let across = 46.0 + (x - number(&self.said["from"]["x"])) * scale;
        let down = 8.0 + (number(&self.said["to"]["y"]) - y) * scale;
        assert!(across < self.width as f64 && down < self.height as f64, "({x}, {y}) is in the image");
        let start = (down as usize * self.width + across as usize) * 3;
        self.pixels[start..start + 3].try_into().unwrap()
    }
}

const GROUND: [u8; 3] = [0x12, 0x14, 0x18];

/// Two Stations 20 m apart with a conveyor between, in a hall with a pillar in the second.
fn line_in_a_hall(name: &str) -> Setup {
    let setup = Setup::new(name);
    let hall = json!({ "outline": [[0, 0], [40, 0], [40, 20], [0, 20]], "pillars": [{ "size": [1, 1], "at": [30, 10] }], "keep_clear": [{ "name": "Aisle", "area": [[0, 1], [40, 1], [40, 3], [0, 3]] }] });
    setup.ok("set_layout", json!({ "path": "layouts/hall.json", "hall": hall }));
    let size = json!({ "length": 4, "width": 4, "height": 2 });
    let text = json!({ "format_version": 5, "layout": { "name": "hall" }, "instances": [
        { "name": "Saw", "class": "Station", "position": { "x": 8, "y": 10 }, "attributes": { "dimensions": size } },
        { "name": "Belt", "class": "Conveyor", "position": { "x": 10, "y": 10 }, "attributes": { "path": [{ "straight": 18 }] } },
        { "name": "Mill", "class": "Station", "position": { "x": 30, "y": 10 }, "attributes": { "dimensions": size } }
    ], "connections": [{ "from": "Saw", "to": "Belt", "exit": 1, "entrance": 1 }, { "from": "Belt", "to": "Mill", "exit": 1, "entrance": 1 }] });
    setup.ok("write_model", json!({ "path": "line.json", "text": text.to_string() }));
    setup
}

#[test]
fn a_model_is_drawn_in_its_hall_with_what_doesnt_fit_marked() {
    let setup = line_in_a_hall("draw-hall");
    let image = Image::of(&setup, json!({ "path": "line.json" }));
    assert_eq!((&image.said["objects"], &image.said["out_of_place"], image.said.get("notes")), (&json!(3), &json!(["Mill"]), None), "{}", image.said);
    assert_eq!(image.width.max(image.height), 1568);
    assert_eq!(image.at(6.3, 16.5), GROUND);
    let grey = image.at(8.0, 11.0);
    assert!(grey[0] > 80 && grey[0] < 130 && grey[2] > grey[0], "the Saw: {grey:?}");
    let pillar = image.at(30.0, 10.0);
    assert!(pillar[0] > 240 && pillar[2] < 60, "the pillar lies over the Mill: {pillar:?}");
    let red = image.at(28.0, 11.5);
    assert!(red[0] > 150 && red[1] < 140, "the Mill's edge: {red:?}");
    let aisle = image.at(35.3, 2.4);
    assert!(aisle[0] > GROUND[0] + 15 && aisle[0] > aisle[2], "the aisle: {aisle:?}");
    assert_ne!(image.at(20.0, 0.0), GROUND, "a wall");
}

#[test]
fn around_objects_only_what_is_near_shows() {
    let setup = line_in_a_hall("draw-around");
    let image = Image::of(&setup, json!({ "path": "line.json", "around": ["Saw"] }));
    assert_eq!((&image.said["from"], &image.said["to"]), (&json!({ "x": 4.8, "y": 6.8 }), &json!({ "x": 11.2, "y": 13.2 })), "{}", image.said);
    assert_eq!(image.said["objects"], 2, "the Mill is too far away");
    let unknown = setup.err("draw_model", json!({ "path": "line.json", "around": ["Drill"] }));
    assert!(unknown["kind"] == "not_found" && unknown["message"].as_str().unwrap().contains("no instance called `Drill`"), "{unknown}");
}

#[test]
fn a_layout_alone_shows_its_hall_and_says_when_there_is_nothing_to_draw() {
    let setup = line_in_a_hall("draw-layout");
    let image = Image::of(&setup, json!({ "path": "layouts/hall.json" }));
    assert_eq!(image.said["objects"], 0);
    assert!(image.at(30.0, 10.0)[0] > 240, "the pillar");
    setup.ok("set_layout", json!({ "path": "layouts/empty.json" }));
    let empty = setup.err("draw_model", json!({ "path": "layouts/empty.json" }));
    assert!(empty["message"].as_str().unwrap().contains("nothing to draw"), "{empty}");
    let around = setup.err("draw_model", json!({ "path": "layouts/hall.json", "around": ["Saw"] }));
    assert_eq!(around["kind"], "invalid_input");
}

/// Agents build over several calls, so a model with problems is drawn too.
#[test]
fn a_model_with_problems_and_objects_without_a_place_is_drawn_as_far_as_it_can_be_read() {
    let setup = Setup::new("draw-problems");
    let text = json!({ "format_version": 5, "layout": { "name": "nowhere" }, "instances": [
        { "name": "In", "class": "Source" }, { "name": "Odd", "class": "Lathe" }, { "name": "Out", "class": "Drain", "position": { "x": 30, "y": 0 } }
    ], "connections": [{ "from": "In", "to": "Gone", "exit": 1, "entrance": 1 }] });
    setup.folder.write("odd.json", &text.to_string());
    let image = Image::of(&setup, json!({ "path": "odd.json" }));
    assert_eq!((&image.said["objects"], &image.said["without_position"]), (&json!(3), &json!(2)), "{}", image.said);
    let notes = image.said["notes"].to_string();
    assert!(notes.contains("there is no layout `nowhere`") && notes.contains("the model has"), "{notes}");
}

#[test]
fn a_layouts_drawings_show_only_when_asked_for_and_lie_where_the_layout_says() {
    let setup = line_in_a_hall("draw-drawings");
    // A square of 10 by 10 without a unit, its lower left corner at 0.
    let line = |x: f64, y: f64, to_x: f64, to_y: f64| format!("  0\nLINE\n  8\nWalls\n 62\n1\n 10\n{x}\n 20\n{y}\n 11\n{to_x}\n 21\n{to_y}\n");
    let square = [line(0.0, 0.0, 10.0, 0.0), line(10.0, 0.0, 10.0, 10.0), line(10.0, 10.0, 0.0, 10.0), line(0.0, 10.0, 0.0, 0.0)].concat();
    setup.folder.write("layouts/drawings/plan.dxf", &format!("  0\nSECTION\n  2\nENTITIES\n{square}  0\nENDSEC\n  0\nEOF\n"));
    setup.ok("set_layout", json!({ "path": "layouts/hall.json", "drawings": [{ "file": "plan.dxf" }] }));
    let without = Image::of(&setup, json!({ "path": "line.json" }));
    let note = Image::of(&setup, json!({ "path": "line.json", "drawings": true })).said["notes"].to_string();
    assert!(note.contains("plan.dxf") && note.contains("set_layout"), "one without a unit isn't shown: {note}");

    setup.ok("set_layout", json!({ "path": "layouts/hall.json", "drawings": [{ "file": "plan.dxf", "unit": "dm", "scale": "1:10", "position": { "x": 15, "y": 5 } }] }));
    let with = Image::of(&setup, json!({ "path": "line.json", "drawings": true }));
    let red = |image: &Image| (0..40).any(|step| image.at(17.0, 14.9 + step as f64 * 0.005)[0] > 100);
    assert!(red(&with), "the square's upper side, at y = 15");
    assert!(!red(&without));
}

/// A name never covers another: those without room are counted.
#[test]
fn names_that_have_no_room_are_left_out_and_counted() {
    let setup = Setup::new("draw-names");
    let stations: Vec<Value> = (0..400).map(|at| json!({ "name": format!("Station with a long name {at}"), "class": "Station", "position": { "x": 2 * (at % 20), "y": 2 * (at / 20) } })).collect();
    setup.ok("write_model", json!({ "path": "many.json", "text": json!({ "format_version": 5, "instances": stations, "connections": [] }).to_string() }));
    let image = Image::of(&setup, json!({ "path": "many.json" }));
    let left_out = image.said["names_left_out"].as_u64().unwrap();
    assert!(left_out > 100 && left_out < 400, "{}", image.said);
    let close = Image::of(&setup, json!({ "path": "many.json", "around": ["Station with a long name 210"] }));
    assert!(close.said.get("names_left_out").is_none_or(|left_out| left_out.as_u64() < Some(9)), "{}", close.said);
}

/// A table is drawn as the canvas draws it: a grid of lines over its ground.
#[test]
fn a_table_is_drawn_as_a_grid() {
    let setup = Setup::new("draw-table");
    let text = json!({ "format_version": 5, "instances": [
        { "name": "Times", "class": "Table", "position": { "x": 0, "y": 0 }, "attributes": { "dimensions": { "length": 12, "width": 12, "height": 1 } } },
        { "name": "Saw", "class": "Station", "position": { "x": 20, "y": 0 } }
    ] });
    setup.ok("write_model", json!({ "path": "line.json", "text": text.to_string() }));
    let image = Image::of(&setup, json!({ "path": "line.json" }));
    let across: std::collections::BTreeSet<[u8; 3]> = (0..1190).map(|step| image.at(-5.95 + f64::from(step) / 100.0, 1.0)).collect();
    let blue = |colour: &&[u8; 3]| colour[2] > colour[0] + 60;
    assert!(across.iter().any(|colour| blue(&colour)), "its lines: {across:?}");
    assert!(across.iter().any(|colour| !blue(&colour)), "and the ground between them: {across:?}");
}
