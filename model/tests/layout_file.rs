//! Layout files, `layouts/<name>.json`, and a model's `layout` (ADR 0046, spec issue 416, PR L1):
//! read by hand with every problem at its JSON Pointer, saved in one canonical form, and described
//! by a published JSON Schema, `models/layout-file.schema.json`, kept from drifting from the
//! reader.
//!
//! After changing the format, write the schema file again with:
//! `cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file`

use crabsim_model::layout::{drawing_path, layout_name_problem, layout_path, LengthUnit, Point, Scale};
use crabsim_model::schema::{layout_schema, layout_schema_text};
use crabsim_model::{fixed_layout_form, is_layout, load, load_layout, load_layout_what_can_be_read, Drawing, Layout, LayoutUse, Problem};
use serde_json::{json, Value};
use std::path::PathBuf;

const SCHEMA_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/layout-file.schema.json");

/// Every field there is: a site plan in centimetres at 1:100 and far from its zero, turned and
/// fainter, over a plain one.
fn hall() -> Value {
    json!({
        "$schema": "../layout-file.schema.json",
        "layout_version": 1,
        "description": "Hall 3 as built",
        "drawings": [
            { "file": "machines.dxf" },
            { "file": "Hall 3.DXF", "unit": "cm", "scale": "1:100", "base_point": { "x": 345678.5, "y": 5512345.0 },
              "position": { "x": -2.5, "y": 1.0 }, "rotation_degrees": 90.0, "strength": "40%", "layers_off": ["Dimensions", "0"] }
        ],
        "hall": {
            "outline": [[0.0, 0.0], [72.0, 0.0], [72.0, 48.0], [0.0, 48.0]],
            "wall_height": 8.0,
            "pillars": [
                { "size": [0.5, 0.5], "every": [12.0, 12.0], "from": [12.0, 12.0], "to": [60.0, 36.0] },
                { "size": [0.3, 0.4], "at": [30.0, 18.0], "height": 3.0 }
            ],
            "keep_clear": [{ "name": "Aisle", "area": [[0.0, 30.0], [72.0, 30.0], [72.0, 34.0], [0.0, 34.0]], "up_to": 4.0 }],
            "clearance": 0.5
        }
    })
}

fn model(layout: Value) -> Value {
    json!({ "format_version": 5, "layout": layout, "instances": [{ "name": "In", "class": "Source", "attributes": { "interval": "60" } }] })
}

#[track_caller]
fn finds(problems: &[Problem], pointer: &str, part: &str) {
    assert!(problems.iter().any(|problem| problem.pointer == pointer && problem.message.contains(part)), "no problem at {pointer} saying {part:?} in {problems:#?}");
}

#[track_caller]
fn has_problem(file: &Value, pointer: &str, part: &str) {
    finds(&load_layout(&file.to_string()).expect_err("a layout with problems"), pointer, part);
}

/// The hall with one place of it changed.
fn with(pointer: &str, value: Value) -> Value {
    let mut file = hall();
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    match file.pointer_mut(parent).unwrap() {
        Value::Array(items) => items[key.parse::<usize>().unwrap()] = value,
        fields => fields[key] = value,
    }
    file
}

/// An empty project's folder of the test's own, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Folder {
        let folder = std::env::temp_dir().join(format!("crabsim-layouts-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("layouts/drawings")).unwrap();
        Folder(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------- Reading and saving ----------

#[test]
fn a_layout_reads_and_saves_in_one_canonical_form() {
    let layout = load_layout(&hall().to_string()).expect("a valid layout");
    assert_eq!(layout.drawings[0], Drawing::new("machines.dxf"));
    let site = &layout.drawings[1];
    assert_eq!((site.unit, site.scale, site.strength), (Some(LengthUnit::Centimetre), Scale { drawn: 1.0, real: 100.0 }, 0.4));
    assert_eq!((site.base_point, site.position), (Point { x: 345678.5, y: 5512345.0 }, Point { x: -2.5, y: 1.0 }));
    let saved = layout.save();
    assert_eq!(serde_json::from_str::<Value>(&saved).unwrap(), hall(), "already canonical, so saved as it was");
    assert_eq!(load_layout(&saved).unwrap(), layout);
    assert_eq!(load_layout(&saved).unwrap().save(), saved);
}

#[test]
fn saving_leaves_out_what_is_as_it_would_be_anyway() {
    assert_eq!(Layout::default().save(), "{\n  \"layout_version\": 1\n}\n");
    let spelled_out = json!({ "drawings": [{ "layers_off": [], "strength": 1, "rotation_degrees": 0, "position": { "y": 0, "x": "0 mm" }, "base_point": { "x": 0, "y": 0 }, "scale": "1 : 1", "file": "a.dxf" }], "layout_version": 1 });
    let saved = load_layout(&spelled_out.to_string()).unwrap().save();
    assert_eq!(serde_json::from_str::<Value>(&saved).unwrap(), json!({ "layout_version": 1, "drawings": [{ "file": "a.dxf" }] }));
}

#[test]
fn a_layout_is_told_from_a_model_by_what_it_says() {
    assert!(is_layout(&hall()));
    assert!(!is_layout(&model(json!({ "name": "hall 3" }))));
    let problems = load(&hall().to_string()).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:#?}");
    finds(&problems, "", "this is a layout, not a model");
    let problems = load_layout(&model(json!({ "name": "hall 3" })).to_string()).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:#?}");
    finds(&problems, "", "not a layout");
}

// ---------- Where things lie ----------

#[track_caller]
fn at(point: Point, x: f64, y: f64) {
    assert!((point.x - x).abs() < 1e-9 && (point.y - y).abs() < 1e-9, "{point:?} isn't {x}, {y}");
}

#[test]
fn a_drawing_lies_in_the_layout_by_its_base_point_unit_scale_and_turn() {
    let layout = load_layout(&hall().to_string()).unwrap();
    let site = &layout.drawings[1];
    at(site.in_layout(site.base_point, None).unwrap(), -2.5, 1.0);
    // 5 cm to the right on a drawing at 1:100 are 5 m, upwards once it is turned by 90°.
    at(site.in_layout(Point { x: 345683.5, y: 5512345.0 }, Some(LengthUnit::Inch)).unwrap(), -2.5, 6.0);
    let plain = &layout.drawings[0];
    at(plain.in_layout(Point { x: 72000.0, y: 48000.0 }, Some(LengthUnit::Millimetre)).unwrap(), 72.0, 48.0);
    assert_eq!(plain.in_layout(Point::default(), None), None, "neither the layout nor the DXF says its unit");
}

#[test]
fn a_layout_lies_in_the_model_by_its_position_and_turn() {
    let stands = LayoutUse { position: Point { x: 10.0, y: 0.0 }, rotation_degrees: 90.0, ..LayoutUse::new("hall 3") };
    at(stands.in_model(Point { x: 3.0, y: 1.0 }), 9.0, 3.0);
}

#[test]
fn a_layer_is_off_whatever_its_capitals() {
    let layout = load_layout(&hall().to_string()).unwrap();
    assert!(layout.drawings[1].layer_is_off("DIMENSIONS"));
    assert!(!layout.drawings[1].layer_is_off("Walls"));
}

// ---------- Problems ----------

#[test]
fn every_field_of_a_layout_is_checked() {
    has_problem(&with("/layout_version", json!(2)), "/layout_version", "layout version 2 isn't supported: this crabsim reads version 1");
    has_problem(&json!({ "drawings": [] }), "", "`layout_version` is missing");
    has_problem(&with("/drawing", json!([])), "/drawing", "unknown field `drawing` in a layout file: did you mean `drawings`?");
    has_problem(&with("/drawings", json!({})), "/drawings", "should be a list");
    has_problem(&with("/drawings/1/file", json!("drawings/hall.dxf")), "/drawings/1/file", "without its folder");
    has_problem(&with("/drawings/1/file", json!("../hall.dxf")), "/drawings/1/file", "without its folder");
    has_problem(&with("/drawings/1/file", json!("hall.dwg")), "/drawings/1/file", "no DXF file");
    has_problem(&with("/drawings/1/file", json!("Machines.DXF")), "/drawings/1/file", "drawing 0 is this file already");
    has_problem(&with("/drawings/1/unit", json!("metres")), "/drawings/1/unit", "use \"mm\", \"cm\"");
    for scale in [json!(100), json!("100"), json!("1:0"), json!("0:1"), json!("1:-5"), json!("1:100:2"), json!("1:1e3"), json!("1:")] {
        has_problem(&with("/drawings/1/scale", scale), "/drawings/1/scale", "such as \"1:100\"");
    }
    has_problem(&with("/drawings/1/base_point", json!({ "x": "3 m", "y": 0 })), "/drawings/1/base_point/x", "");
    has_problem(&with("/drawings/1/position", json!({ "x": 3 })), "/drawings/1/position", "`y` is missing");
    has_problem(&with("/drawings/1/position", json!({ "x": 3, "y": 0, "z": 1 })), "/drawings/1/position/z", "unknown field `z`");
    has_problem(&with("/drawings/1/strength", json!("140%")), "/drawings/1/strength", "from 0% to 100%, not 140%");
    has_problem(&with("/drawings/1/strength", json!(-0.5)), "/drawings/1/strength", "from 0% to 100%, not -50%");
    has_problem(&with("/drawings/1/layers_off", json!(["Walls", "walls", ""])), "/drawings/1/layers_off/1", "listed twice");
    has_problem(&with("/drawings/1/layers_off", json!(["Walls", "walls", ""])), "/drawings/1/layers_off/2", "can't be empty");
}

#[test]
fn every_field_of_a_hall_is_checked() {
    has_problem(&with("/hall", json!([])), "/hall", "should be an object");
    has_problem(&with("/hall/pillar", json!([])), "/hall/pillar", "did you mean `pillars`?");
    has_problem(&with("/hall/outline", json!({ "x": 72, "y": 48 })), "/hall/outline", "a list of its corners in order");
    has_problem(&with("/hall/outline", json!([[0, 0], [72, 0]])), "/hall/outline", "has 2 corners");
    has_problem(&with("/hall/outline", json!([[0, 0], [72, 0], [36, 0]])), "/hall/outline", "takes no floor");
    has_problem(&with("/hall/outline", json!([[0, 0], [72, 48], [72, 0], [0, 48]])), "/hall/outline", "crosses itself: the side from (0, 0) m to (72, 48) m and the one from (72, 0) m to (0, 48) m");
    has_problem(&with("/hall/outline/1", json!([72])), "/hall/outline/1", "two lengths, along x and along y, such as [72, 48]");
    has_problem(&with("/hall/outline/1", json!({ "x": 72, "y": 0 })), "/hall/outline/1", "two lengths");
    has_problem(&with("/hall/outline/1/0", json!("72 s")), "/hall/outline/1/0", "");
    has_problem(&with("/hall/wall_height", json!(0)), "/hall/wall_height", "above 0");
    has_problem(&with("/hall/clearance", json!(-0.5)), "/hall/clearance", "can't be below 0");
    has_problem(&with("/hall/pillars", json!({ "size": [0.5, 0.5], "at": [1, 1] })), "/hall/pillars", "should be a list, such as [{\"size\"");
    has_problem(&with("/hall/pillars/1", json!({ "at": [1, 1] })), "/hall/pillars/1", "`size` is missing: how thick a pillar is");
    has_problem(&with("/hall/pillars/1", json!({ "size": [0.5, 0.5] })), "/hall/pillars/1", "one pillar has its place in `at`, and a grid has");
    has_problem(&with("/hall/pillars/1/every", json!([12, 12])), "/hall/pillars/1", "one pillar has its place in `at`, and a grid has");
    has_problem(&with("/hall/pillars/1/size", json!([0.5, 0])), "/hall/pillars/1/size", "above 0 both ways");
    has_problem(&with("/hall/pillars/1/height", json!(-1)), "/hall/pillars/1/height", "above 0");
    has_problem(&with("/hall/pillars/0/every", json!([12, 0])), "/hall/pillars/0/every", "above 0, such as [12, 12]");
    has_problem(&with("/hall/pillars/0/every", json!([12, 0.001])), "/hall/pillars/0", "a hall can have 10000 at most");
    has_problem(&with("/hall/pillars/0/to", json!([6, 36])), "/hall/pillars/0/to", "`to` lies beyond its `from`");
    let area = json!({ "name": "Aisle", "area": [[0, 0], [1, 0], [1, 1]] });
    has_problem(&with("/hall/keep_clear", json!([area, area])), "/hall/keep_clear/1/name", "another area is called `Aisle` already");
    has_problem(&with("/hall/keep_clear/0/name", json!(" ")), "/hall/keep_clear/0/name", "needs a name");
    has_problem(&with("/hall/keep_clear/0", json!({})), "/hall/keep_clear/0", "`area` is missing");
    has_problem(&with("/hall/keep_clear/0/area", json!([])), "/hall/keep_clear/0/area", "has 0 corners");
    has_problem(&with("/hall/keep_clear/0/up_to", json!("0 m")), "/hall/keep_clear/0/up_to", "above 0");
}

#[test]
fn what_of_a_hall_cant_be_read_is_said_once() {
    let hall = json!({ "outline": [1, [0, "x"]], "pillars": [3, { "size": 1, "at": [0, 0] }], "keep_clear": [{}, { "name": 3, "area": 4 }] });
    let problems = load_layout(&with("/hall", hall).to_string()).unwrap_err();
    let mut at: Vec<&str> = problems.iter().map(|problem| problem.pointer.as_str()).collect();
    at.sort();
    let area = "/hall/keep_clear";
    let expected = [format!("{area}/0"), format!("{area}/0"), format!("{area}/1/area"), format!("{area}/1/name")];
    let expected: Vec<&str> = expected.iter().map(String::as_str).chain(["/hall/outline/0", "/hall/outline/1/1", "/hall/pillars/0", "/hall/pillars/1/size"]).collect();
    assert_eq!(at, expected, "{problems:#?}");
}

#[test]
fn a_halls_points_take_one_line_each() {
    let saved = load_layout(&hall().to_string()).unwrap().save();
    assert!(saved.contains("    \"outline\": [\n      [0.0, 0.0],\n      [72.0, 0.0],\n"), "{saved}");
    assert!(saved.contains("        \"size\": [0.5, 0.5],\n        \"every\": [12.0, 12.0],\n"), "{saved}");
    // A list of anything else stays as it is, whatever is in it.
    let odd = json!({ "layout_version": 1, "hall": { "outline": [1, 2, "a [", [], [3, []], {}] } });
    let fixed = fixed_layout_form(odd.clone());
    assert_eq!(fixed, format!("{}\n", serde_json::to_string_pretty(&odd).unwrap()));
}

#[test]
fn an_outline_that_ends_where_it_began_is_read_without_its_last_corner() {
    let closed = with("/hall/outline", json!([[0, 0], ["7200 cm", 0], [72, 48], [0, 48], [0, 0]]));
    assert_eq!(load_layout(&closed.to_string()).unwrap(), load_layout(&hall().to_string()).unwrap());
}

#[test]
fn a_hall_of_which_nothing_is_known_isnt_saved() {
    let empty = json!({ "layout_version": 1, "hall": { "outline": [], "pillars": [], "clearance": 0 } });
    let layout = load_layout(&empty.to_string()).unwrap();
    assert!(layout.hall.is_empty());
    assert_eq!(layout, Layout::default());
    assert_eq!(layout.save(), Layout::default().save());
}

#[test]
fn what_cant_be_read_is_said_once() {
    let file = json!({ "layout_version": 1, "drawings": [{ "file": 3, "layers_off": [1, 2] }, {}, "hall.dxf"] });
    let problems = load_layout(&file.to_string()).unwrap_err();
    let at: Vec<&str> = problems.iter().map(|problem| problem.pointer.as_str()).collect();
    assert_eq!(at, ["/drawings/0/file", "/drawings/0/layers_off/0", "/drawings/0/layers_off/1", "/drawings/1", "/drawings/2"], "{problems:#?}");
}

#[test]
fn a_layout_built_in_code_is_checked_as_a_file_would_be() {
    let mut layout = Layout { drawings: vec![Drawing { strength: f64::NAN, scale: Scale { drawn: 0.0, real: 1.0 }, ..Drawing::new("hall") }], ..Layout::default() };
    let at: Vec<String> = layout.check().into_iter().map(|problem| problem.pointer).collect();
    assert_eq!(at, ["/drawings/0/file", "/drawings/0/scale", "/drawings/0/strength"]);
    layout.drawings = vec![Drawing::new("hall.dxf")];
    assert_eq!(layout.check(), vec![]);
}

/// Whatever one value of a layout is replaced by, reading it never panics, and what is accepted
/// saves and reads back as it was.
#[test]
fn any_one_value_wrong_is_read_without_a_panic() {
    fn places(value: &Value, at: String, found: &mut Vec<String>) {
        found.push(at.clone());
        match value {
            Value::Object(fields) => fields.iter().for_each(|(key, value)| places(value, format!("{at}/{key}"), found)),
            Value::Array(items) => items.iter().enumerate().for_each(|(index, value)| places(value, format!("{at}/{index}"), found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    // `$schema` holds no `/` or `~`, so every key is its own pointer.
    places(&hall(), String::new(), &mut found);
    let validator = jsonschema::validator_for(&layout_schema()).unwrap();
    for pointer in &found {
        for wrong in [Value::Null, json!("x"), json!(""), json!(-1), json!(0), json!(1e300), json!({}), json!([null, 3]), json!("1:0.0001"), json!(true)] {
            let mut file = hall();
            *file.pointer_mut(pointer).unwrap() = wrong;
            let fixed = fixed_layout_form(file.clone());
            assert_eq!(serde_json::from_str::<Value>(&fixed).unwrap(), file, "the fixed form changes no value");
            let (layout, problems) = load_layout_what_can_be_read(&fixed);
            if problems.is_empty() {
                assert_eq!(load_layout(&layout.save()).unwrap(), layout, "{fixed}");
                assert!(validator.is_valid(&file), "the reader accepts what the schema refuses: {fixed}");
            }
        }
    }
    assert!(load_layout("{").is_err());
}

// ---------- A model's layout ----------

#[test]
fn a_model_names_the_layout_it_stands_in() {
    let file = model(json!({ "name": "hall 3", "position": { "x": 4, "y": "250 cm" }, "rotation_degrees": 90 }));
    let read = load(&file.to_string()).expect("a valid model");
    assert_eq!(read.layout, Some(LayoutUse { name: "hall 3".into(), position: Point { x: 4.0, y: 2.5 }, rotation_degrees: 90.0 }));
    let saved = read.save();
    assert_eq!(load(&saved).unwrap(), read);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["layout"], json!({ "name": "hall 3", "position": { "x": 4.0, "y": 2.5 }, "rotation_degrees": 90.0 }));
    // Where the layout's zero is the model's, its name says it all.
    let plain = load(&model(json!({ "name": "hall 3", "position": { "x": 0, "y": 0 }, "rotation_degrees": 0 })).to_string()).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&plain.save()).unwrap()["layout"], json!({ "name": "hall 3" }));
}

#[test]
fn a_models_layout_is_checked() {
    let problems = |layout: Value| load(&model(layout).to_string()).expect_err("a model with problems");
    finds(&problems(json!("hall 3")), "/layout", "such as {\"name\": \"hall 3\"}");
    finds(&problems(json!({ "position": { "x": 0, "y": 0 } })), "/layout", "`name` is missing");
    finds(&problems(json!({ "name": "" })), "/layout/name", "can't be empty");
    finds(&problems(json!({ "name": "layouts/hall 3" })), "/layout/name", "without its folder");
    finds(&problems(json!({ "name": "hall 3", "rotation": 90 })), "/layout/rotation", "unknown field `rotation` in a model's layout");
    finds(&problems(json!({ "name": "hall 3", "rotation_degrees": "3 m" })), "/layout/rotation_degrees", "");
    assert_eq!(problems(json!({ "name": 3 })).len(), 1);
}

#[test]
fn a_layouts_name_is_one_files_on_every_system() {
    for name in ["hall 3", "Halle Süd", "v1.2", "3"] {
        assert_eq!(layout_name_problem(name), None, "{name}");
    }
    for name in ["", " hall", "hall ", "hall.", "..", "a/b", r"a\b", "a:b", "a?", "a\nb"] {
        assert!(layout_name_problem(name).is_some(), "{name:?}");
    }
}

// ---------- Warnings ----------

#[test]
fn a_layout_that_isnt_there_or_cant_be_read_is_a_warning() {
    let folder = Folder::new("model");
    let read = load(&model(json!({ "name": "hall 3" })).to_string()).unwrap();
    finds(&read.layout_warnings(&folder.0), "/layout/name", "there is no layout `hall 3`");
    std::fs::write(layout_path(&folder.0, "hall 4"), hall().to_string()).unwrap();
    finds(&read.layout_warnings(&folder.0), "/layout/name", "did you mean `hall 4`?");
    std::fs::write(layout_path(&folder.0, "hall 3"), with("/layout_version", json!(9)).to_string()).unwrap();
    finds(&read.layout_warnings(&folder.0), "/layout/name", "layout version 9 isn't supported");
    std::fs::write(layout_path(&folder.0, "hall 3"), model(json!({ "name": "hall 4" })).to_string()).unwrap();
    finds(&read.layout_warnings(&folder.0), "/layout/name", "not a layout");
    std::fs::write(layout_path(&folder.0, "hall 3"), hall().to_string()).unwrap();
    assert_eq!(read.layout_warnings(&folder.0), vec![]);
    let none = load(&json!({ "format_version": 5, "instances": [] }).to_string()).unwrap();
    assert_eq!(none.layout_warnings(&folder.0), vec![]);
}

#[test]
fn a_drawing_whose_file_isnt_there_is_a_warning() {
    let folder = Folder::new("drawing");
    let layout = load_layout(&hall().to_string()).unwrap();
    std::fs::write(drawing_path(&folder.0, "Hall 3.DXF"), "0\nEOF\n").unwrap();
    std::fs::write(drawing_path(&folder.0, "machine.dxf"), "0\nEOF\n").unwrap();
    let warnings = layout.warnings(&folder.0);
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    finds(&warnings, "/drawings/0/file", "there is no `layouts/drawings/machines.dxf`, so the drawing doesn't show: did you mean `machine.dxf`?");
}

// ---------- The schema ----------

#[test]
#[ignore = "writes models/layout-file.schema.json: run it after changing the layout format"]
fn write_the_layout_schema_file() {
    std::fs::write(SCHEMA_FILE, layout_schema_text()).unwrap();
}

#[test]
fn the_committed_layout_schema_is_the_generated_one() {
    let committed = std::fs::read_to_string(SCHEMA_FILE).expect("models/layout-file.schema.json exists").replace("\r\n", "\n");
    assert!(
        committed == layout_schema_text(),
        "models/layout-file.schema.json is out of date: run `cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file`"
    );
}

#[test]
fn every_layout_the_reader_accepts_passes_the_schema() {
    let validator = jsonschema::validator_for(&layout_schema()).unwrap();
    let mut files = vec![hall(), json!({ "layout_version": 1 })];
    files.extend(LengthUnit::ALL.map(|unit| with("/drawings/1/unit", json!(unit.name()))));
    files.extend(["1:1", " 2 : 1", "1:2.5", ".5:1"].map(|scale| with("/drawings/1/scale", json!(scale))));
    files.extend([json!("0%"), json!("100%"), json!(1), json!(0.25), json!("12.5 %")].map(|strength| with("/drawings/1/strength", strength)));
    files.extend([json!({}), json!({ "outline": [] }), json!({ "outline": [[0, 0], [1, 0], ["100 cm", 1], [0, 0]], "clearance": 0 })].map(|hall| with("/hall", hall)));
    files.push(with("/hall/pillars/0", json!({ "size": ["50 cm", 0.5], "every": [12, 0], "from": [12, 6], "to": [60, 6] })));
    files.push(with("/hall/pillars/0", json!({ "size": [0.5, 0.5], "at": [-3, "-2 m"], "height": "3 m" })));
    files.extend(["a.dxf", "Süd.v2.Dxf"].map(|file| with("/drawings/1/file", json!(file))));
    for file in files {
        assert!(load_layout(&file.to_string()).is_ok(), "the reader accepts {file}");
        let errors: Vec<String> = validator.iter_errors(&file).map(|error| format!("{} at {}", error, error.instance_path())).collect();
        assert!(errors.is_empty(), "{file}: {errors:#?}");
    }
}

#[test]
fn shape_mistakes_fail_the_schema_as_well_as_the_reader() {
    let validator = jsonschema::validator_for(&layout_schema()).unwrap();
    let mistakes = [
        ("an unknown field", with("/seed", json!(3))),
        ("another version", with("/layout_version", json!(2))),
        ("a drawing without its file", with("/drawings/0", json!({ "unit": "mm" }))),
        ("a drawing that isn't a DXF", with("/drawings/0/file", json!("hall.png"))),
        ("a drawing in a folder", with("/drawings/0/file", json!("cad/hall.dxf"))),
        ("a unit there is none of", with("/drawings/0/unit", json!("yard"))),
        ("a scale as a number", with("/drawings/0/scale", json!(100))),
        ("a position in seconds", with("/drawings/1/position/x", json!("3 s"))),
        ("a base point with a unit", with("/drawings/1/base_point/x", json!("3 m"))),
        ("a height", with("/drawings/1/position/z", json!(1))),
        ("a strength above 100%", with("/drawings/1/strength", json!("101%"))),
        ("a strength above 1", with("/drawings/1/strength", json!(40))),
        ("a layer of no name", with("/drawings/1/layers_off", json!([""]))),
        ("a corner of one number", with("/hall/outline/0", json!([1]))),
        ("a corner of three", with("/hall/outline/0", json!([1, 2, 3]))),
        ("walls of no height", with("/hall/wall_height", json!(0))),
        ("a pillar without its size", with("/hall/pillars/0", json!({ "at": [1, 1] }))),
        ("a pillar without its place", with("/hall/pillars/0", json!({ "size": [1, 1] }))),
        ("a pillar that is a grid too", with("/hall/pillars/1/every", json!([12, 12]))),
        ("a pillar of no size", with("/hall/pillars/1/size", json!([0, 1]))),
        ("a grid without its end", with("/hall/pillars/0", json!({ "size": [1, 1], "every": [12, 12], "from": [0, 0] }))),
        ("an area without a name", with("/hall/keep_clear/0", json!({ "area": [[0, 0], [1, 0], [1, 1]] }))),
        ("an area of two corners", with("/hall/keep_clear/0/area", json!([[0, 0], [1, 0]]))),
        ("a clearance below 0", with("/hall/clearance", json!(-1))),
    ];
    for (what, file) in mistakes {
        assert!(load_layout(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!validator.is_valid(&file), "the schema refuses {what}");
    }
}
