//! The published JSON Schema: generated from `crabsim_model::schema`, committed as
//! `models/model-file.schema.json`, and kept from drifting away from what the reader accepts.
//!
//! After changing the format, write the file again with:
//! `cargo test -p crabsim-model --test schema -- --ignored write_the_schema_file`

use crabsim::time::format_time_exact;
use crabsim::SimTime;
use crabsim_model::schema::{schema, schema_text};
use crabsim_model::{load, Attribute};
use serde_json::{json, Value};

mod common;
use common::valid_files;

const SCHEMA_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/model-file.schema.json");

fn validator() -> jsonschema::Validator {
    jsonschema::validator_for(&schema()).expect("the schema is a valid JSON Schema")
}

fn passes_schema(file: &Value) -> bool {
    validator().is_valid(file)
}

// ---------- The committed file ----------

#[test]
#[ignore = "writes models/model-file.schema.json: run it after changing the format"]
fn write_the_schema_file() {
    std::fs::write(SCHEMA_FILE, schema_text()).unwrap();
}

#[test]
fn the_committed_schema_is_the_generated_one() {
    let committed = std::fs::read_to_string(SCHEMA_FILE).expect("models/model-file.schema.json exists").replace("\r\n", "\n");
    assert!(
        committed == schema_text(),
        "models/model-file.schema.json is out of date: run `cargo test -p crabsim-model --test schema -- --ignored write_the_schema_file`"
    );
}

#[test]
fn the_demo_file_points_editors_at_the_schema() {
    let demo = &valid_files()[0];
    assert_eq!(demo["$schema"], "./model-file.schema.json");
}

// ---------- The schema and the reader agree ----------

#[test]
fn every_file_the_reader_accepts_passes_the_schema() {
    for file in valid_files() {
        assert!(load(&file.to_string()).is_ok(), "the reader accepts {file}");
        let errors: Vec<String> = validator().iter_errors(&file).map(|error| format!("{} at {}", error, error.instance_path())).collect();
        assert!(errors.is_empty(), "{errors:#?}");
    }
}

#[test]
fn the_schema_has_every_attribute_and_no_others() {
    let schema = schema();
    let mut in_schema: Vec<&str> =
        schema["$defs"]["AttributesFile"]["properties"].as_object().unwrap().keys().map(String::as_str).collect();
    // What files before ADR 0044 call `own_attributes` is still read.
    let mut known: Vec<&str> = Attribute::ALL.iter().map(|attribute| attribute.name()).chain(["mu_attributes"]).collect();
    in_schema.sort();
    known.sort();
    assert_eq!(in_schema, known);
}

#[test]
fn shape_mistakes_fail_the_schema_as_well_as_the_reader() {
    let base = || valid_files().remove(1);
    let mistakes: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("an unknown field", Box::new(|file| file["seed"] = json!(3))),
        ("an unknown attribute", Box::new(|file| file["classes"][0]["attributes"]["proces_time"] = json!({ "rules": [], "default": "10" }))),
        ("a null instead of leaving a field out", Box::new(|file| file["description"] = Value::Null)),
        ("another format version", Box::new(|file| file["format_version"] = json!(1))),
        ("successors on an instance", Box::new(|file| file["instances"][5]["successors"] = json!(["Out"]))),
        ("an exit of 0", Box::new(|file| file["connections"][0]["exit"] = json!(0))),
        ("a connection without an entrance", Box::new(|file| { file["connections"][0].as_object_mut().unwrap().remove("entrance"); })),
        ("a connection with a field it doesn't have", Box::new(|file| file["connections"][0]["share"] = json!(0.5))),
        ("a missing name", Box::new(|file| { file["instances"][1].as_object_mut().unwrap().remove("name"); })),
        ("a name with a space at the end", Box::new(|file| file["instances"][6]["name"] = json!("Out "))),
        ("an instance's name holding `/`", Box::new(|file| file["instances"][6]["name"] = json!("Out/1"))),
        ("an instance's name holding `@`", Box::new(|file| file["instances"][6]["name"] = json!("Out@1"))),
        ("a class's path with an empty part", Box::new(|file| file["classes"][0]["name"] = json!("Mills//Mill"))),
        ("a class's path with a space at the end of a part", Box::new(|file| file["classes"][0]["name"] = json!("Mills /Mill"))),
        ("a class's path holding `@`", Box::new(|file| file["classes"][0]["name"] = json!("mills@2/Mill"))),
        ("a folder that isn't a path", Box::new(|file| file["folders"] = json!(["Mills/"]))),
        ("a library's entry without its version", Box::new(|file| file["libraries"] = json!({ "conveyors": { "kept": [3] } }))),
        ("a library's entry with a field it doesn't have", Box::new(|file| file["libraries"] = json!({ "conveyors": { "version": 4, "keep": [3] } }))),
        ("a kept version of 0", Box::new(|file| file["libraries"] = json!({ "conveyors": { "version": 4, "kept": [0] } }))),
        ("a time that isn't one", Box::new(|file| file["classes"][0]["attributes"]["process_time"] = json!("soon"))),
        ("a time as a number", Box::new(|file| file["classes"][0]["attributes"]["process_time"] = json!(90))),
        ("an availability of 1", Box::new(|file| file["classes"][1]["attributes"]["failures"]["availability"] = json!(1))),
        ("two kinds of repair time", Box::new(|file| file["classes"][3]["attributes"]["failures"]["repair_time"]["uniform"] = json!({ "min": "1", "max": "2" }))),
        ("an Erlang k of 0", Box::new(|file| file["classes"][0]["attributes"]["failures"]["repair_time"]["erlang"]["k"] = json!(0))),
        ("a capacity of 0", Box::new(|file| file["classes"][4]["attributes"]["capacity"] = json!(0))),
        ("a capacity below -1", Box::new(|file| file["classes"][4]["attributes"]["capacity"] = json!(-2))),
        ("a capacity in words", Box::new(|file| file["classes"][4]["attributes"]["capacity"] = json!("lots"))),
        ("an unknown exit strategy", Box::new(|file| file["classes"][4]["attributes"]["exit_strategy"] = json!("random"))),
        ("a dwelling time as a number", Box::new(|file| file["classes"][4]["attributes"]["dwelling_time"] = json!(30))),
        ("a length of 0", Box::new(|file| file["classes"][0]["attributes"]["dimensions"]["length"] = json!(0))),
        ("a position without y", Box::new(|file| { file["instances"][0]["position"].as_object_mut().unwrap().remove("y"); })),
        ("an unknown distribution", Box::new(|file| file["instances"][1]["attributes"]["distribution"] = json!("random"))),
        ("weighing by something that isn't a number", Box::new(|file| file["classes"][0]["attributes"]["distribution"]["weighted"]["by"] = json!("description"))),
        ("a weighted distribution without `by`", Box::new(|file| file["instances"][0]["attributes"]["distribution"] = json!({ "weighted": {} }))),
        ("an empty list of drains", Box::new(|file| file["classes"][0]["attributes"]["distribution"]["weighted"]["drains"] = json!([]))),
        ("an MU of no length", Box::new(|file| file["classes"][7]["attributes"]["length"] = json!(0))),
        ("a booking point beyond the rear", Box::new(|file| file["classes"][7]["attributes"]["booking_point"] = json!(1.5))),
        ("an MU class as a number", Box::new(|file| file["instances"][0]["attributes"]["mu_class"] = json!(3))),
        ("an MU value counted from where there is none", Box::new(|file| file["instances"][0]["attributes"]["mu_values"]["height"] = json!({ "from": "elsewhere" }))),
        ("an MU value that isn't a number", Box::new(|file| file["instances"][0]["attributes"]["mu_values"]["width"] = json!("wide"))),
        ("a conveyor without a path", Box::new(|file| file["instances"][9]["attributes"]["path"] = json!([]))),
        ("a straight of 0", Box::new(|file| file["instances"][9]["attributes"]["path"][0]["straight"] = json!(0))),
        ("a conveyor standing still", Box::new(|file| file["instances"][9]["attributes"]["speed"] = json!(0))),
        ("a gap below 0", Box::new(|file| file["instances"][9]["attributes"]["gap"] = json!(-1))),
        ("a segment of two kinds", Box::new(|file| file["instances"][9]["attributes"]["path"][0]["curve"] = json!(1))),
        ("an arc without an angle", Box::new(|file| file["instances"][9]["attributes"]["path"][3] = json!({ "arc": { "radius": 2 } }))),
        ("an arc of no radius", Box::new(|file| file["instances"][9]["attributes"]["path"][3]["arc"]["radius"] = json!(0))),
        ("a field an arc hasn't", Box::new(|file| file["instances"][9]["attributes"]["path"][3]["arc"]["turns"] = json!(1))),
        ("a transition to a word that isn't straight", Box::new(|file| file["instances"][9]["attributes"]["path"][4]["transition"]["to_radius"] = json!("round"))),
        ("a helix without a rise", Box::new(|file| file["instances"][9]["attributes"]["path"][5] = json!({ "helix": { "radius": 1, "turns": 1 } }))),
        ("a straight with a rise as text", Box::new(|file| file["instances"][9]["attributes"]["path"][1]["straight"]["rise"] = json!("up"))),
        ("a direction there is none of", Box::new(|file| file["instances"][9]["attributes"]["direction"] = json!("sideways"))),
        ("a min_radius of 0", Box::new(|file| file["instances"][9]["attributes"]["min_radius"] = json!(0))),
        ("a max_incline of 90", Box::new(|file| file["instances"][9]["attributes"]["max_incline"] = json!(90))),
        ("a request in a state there is none of", Box::new(|file| file["requests"][0]["state"] = json!("met"))),
        ("an answer there is none of", Box::new(|file| file["requests"][0]["thread"][0]["answer"] = json!("maybe"))),
        ("a removal with a line's fields", Box::new(|file| file["requests"][1]["drafts"][1]["text"] = json!("S.mus always <= 4"))),
        ("a draft line without its text", Box::new(|file| { file["requests"][1]["drafts"][0].as_object_mut().unwrap().remove("text"); })),
        ("a thread entry without when", Box::new(|file| { file["requests"][0]["thread"][0].as_object_mut().unwrap().remove("at"); })),
    ];
    let cross = || valid_files().remove(2);
    let cross_mistakes: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("a side there is none of", Box::new(|file| file["connections"][3]["to_side"] = json!("up"))),
        ("exits as a list", Box::new(|file| file["instances"][4]["attributes"]["exits"] = json!(["Mill"]))),
        ("exits at a side there is none of", Box::new(|file| file["instances"][4]["attributes"]["exits"] = json!({ "up": ["Mill"] }))),
        ("a switch time as a number", Box::new(|file| file["instances"][4]["attributes"]["switch_time"] = json!(2))),
    ];
    let code = || valid_files().remove(3);
    let code_mistakes: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("an observer in its first form", Box::new(|file| file["classes"][0]["attributes"]["on_change"] = json!({ "code": { "function": "routing.watch" }, "when": ["state = failed"] }))),
        ("a row as a word other than off", Box::new(|file| file["instances"][2]["attributes"]["on_change"]["failed"] = json!("on"))),
        ("a row as a number", Box::new(|file| file["instances"][2]["attributes"]["on_change"]["busy"] = json!(1))),
        ("an observer of nothing", Box::new(|file| file["instances"][2]["attributes"]["on_change"] = json!({}))),
    ];
    let typed = || valid_files().remove(7);
    let typed_mistakes: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("an enum of no words", Box::new(|file| file["enums"]["Size"] = json!([]))),
        ("an enum as one word", Box::new(|file| file["enums"]["Size"] = json!("small"))),
        ("an enum's word as a number", Box::new(|file| file["enums"]["Size"] = json!([1, 2]))),
        ("an enum's name with a space", Box::new(|file| file["enums"]["My size"] = json!(["small"]))),
        ("a length in the unit of a speed", Box::new(|file| file["classes"][0]["attributes"]["length"] = json!("0.5 m/s"))),
        ("a speed in the unit of a length", Box::new(|file| file["instances"][1]["attributes"]["speed"] = json!("0.5 m"))),
        ("an angle as a share", Box::new(|file| file["instances"][1]["attributes"]["max_incline"] = json!("10%"))),
        ("a share as text without its sign", Box::new(|file| file["instances"][1]["attributes"]["failures"][0]["availability"] = json!("0.97"))),
        ("an availability of 100%", Box::new(|file| file["instances"][1]["attributes"]["failures"][0]["availability"] = json!("100%"))),
        ("a booking point beyond the rear in percent", Box::new(|file| file["classes"][0]["attributes"]["booking_point"] = json!("101%"))),
        ("a type that is no name", Box::new(|file| file["classes"][0]["attributes"]["own_attributes"]["layers"]["type"] = json!("a number"))),
    ];
    for (what, change) in typed_mistakes {
        let mut file = typed();
        change(&mut file);
        assert!(load(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!passes_schema(&file), "the schema refuses {what}");
    }
    for (what, change) in code_mistakes {
        let mut file = code();
        change(&mut file);
        assert!(load(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!passes_schema(&file), "the schema refuses {what}");
    }
    for (what, change) in cross_mistakes {
        let mut file = cross();
        change(&mut file);
        assert!(load(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!passes_schema(&file), "the schema refuses {what}");
    }
    for (what, change) in mistakes {
        let mut file = base();
        change(&mut file);
        assert!(load(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!passes_schema(&file), "the schema refuses {what}");
    }
}

#[test]
fn times_the_reader_takes_match_the_schemas_pattern() {
    let with_interval = |time: &str| {
        json!({ "format_version": 3, "instances": [{ "name": "S", "class": "Station", "attributes": { "process_time": time } }] })
    };
    let saved: Vec<String> = [0, 1, 999, 59_000, 90_000, 3_599_999, 86_400_000, 86_401_250, 400 * 86_400_000 + 59_000]
        .into_iter()
        .map(|millis| format_time_exact(SimTime::from_millis(millis)))
        .collect();
    let typed = ["90", "1:30", "01:02:03", "3d", "2d 06:00:00", "2d0:00:01", "0:00:12.5", " 1:30 ", "300s", "5min", "1.5h", "1.5d", "300 s", ".5s", "90000s"];
    for time in saved.iter().map(String::as_str).chain(typed) {
        let file = with_interval(time);
        assert!(load(&file.to_string()).is_ok(), "the reader takes {time:?}");
        assert!(passes_schema(&file), "the schema takes {time:?}");
    }
    for not_a_time in ["soon", "1:2:3:4", "-5", "", "d", "s", "5m", "-5s", "1e3s", "1:30s", "2d 3h", "1h 30min"] {
        let file = with_interval(not_a_time);
        assert!(load(&file.to_string()).is_err(), "the reader refuses {not_a_time:?}");
        assert!(!passes_schema(&file), "the schema refuses {not_a_time:?}");
    }
}

