//! Library files, `library.json` (ADR 0040, spec issue 339, PR M2): read by hand with every
//! problem at its JSON Pointer, saved in one canonical form, and described by a published JSON
//! Schema, `models/library-file.schema.json`, kept from drifting from the reader.
//!
//! After changing the format, write the schema file again with:
//! `cargo test -p crabsim-model --test library_file -- --ignored write_the_library_schema_file`

use crabsim_model::schema::{library_schema, library_schema_text};
use crabsim_model::{load_library, Library, Move, Problem};
use serde_json::{json, Value};

const SCHEMA_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/library-file.schema.json");

/// Robots version 2, building on conveyors 3: a robot cell Station in a folder, a class of it, a
/// pallet MU class deriving from conveyors' and planned through the cell, a folder kept empty,
/// its code and the moves since version 1.
fn robots() -> Value {
    json!({
        "$schema": "./library-file.schema.json",
        "format_version": 2,
        "name": "robots",
        "version": 2,
        "id": "0123456789abcdef0123456789abcdef",
        "description": "Welding robots and their cells",
        "crabsim": "0.1.0",
        "libraries": { "conveyors": 3 },
        "folders": ["Painting"],
        "classes": [
            { "name": "Welding/Robot cell", "parent": "Station", "attributes": {
                "process_time": { "rules": ["when class = Welding/Fixture pallet then 50s"], "default": "00:00:40" },
                "on_entry": { "code": { "function": "robots.count" } } } },
            { "name": "Welding/Fast cell", "parent": "Welding/Robot cell", "attributes": { "process_time": "00:00:30" } },
            { "name": "Welding/Fixture pallet", "parent": "conveyors/Pallet", "attributes": { "work_plan": [{ "at": "Welding/Robot cell" }] } },
            { "name": "Welding/Feeder", "parent": "conveyors/Belt" }
        ],
        "code": ["robots"],
        "moves": [{ "from": "Robot cell", "to": "Welding/Robot cell" }]
    })
}

fn problems(file: &Value) -> Vec<Problem> {
    load_library(&file.to_string()).expect_err("a library with problems")
}

#[track_caller]
fn has_problem(file: &Value, pointer: &str, part: &str) {
    let found = problems(file);
    assert!(found.iter().any(|problem| problem.pointer == pointer && problem.message.contains(part)), "no problem at {pointer} saying {part:?} in {found:#?}");
}

fn validator() -> jsonschema::Validator {
    jsonschema::validator_for(&library_schema()).expect("the library schema is a valid JSON Schema")
}

// ---------- Reading and saving ----------

#[test]
fn a_library_reads_and_saves_in_one_canonical_form() {
    let library = load_library(&robots().to_string()).expect("a valid library");
    assert_eq!((library.name.as_str(), library.version), ("robots", 2));
    assert_eq!(library.id.as_deref(), Some("0123456789abcdef0123456789abcdef"));
    assert_eq!(library.libraries, [("conveyors".to_string(), 3)]);
    assert_eq!(library.code, ["robots"]);
    assert_eq!(library.moves, [Move { from: "Robot cell".into(), to: "Welding/Robot cell".into() }]);
    assert_eq!(library.all_folders(), ["Painting", "Welding"]);
    assert_eq!(library.path_in_model("Welding/Robot cell"), "robots/Welding/Robot cell");
    let saved = library.save();
    assert_eq!(serde_json::from_str::<Value>(&saved).unwrap(), robots(), "already canonical, so saved as it was");
    assert_eq!(load_library(&saved).unwrap(), library);
    assert_eq!(load_library(&saved).unwrap().save(), saved);
}

#[test]
fn saving_writes_the_fields_in_the_format_s_order_and_leaves_out_what_is_empty() {
    let library = Library { name: "tools".into(), version: 1, ..Library::default() };
    assert_eq!(library.check(), vec![]);
    assert_eq!(library.save(), "{\n  \"format_version\": 2,\n  \"name\": \"tools\",\n  \"version\": 1\n}\n");
    let mut shuffled = robots();
    let fields = shuffled.as_object_mut().unwrap();
    let moves = fields.remove("moves").unwrap();
    let name = fields.remove("name").unwrap();
    let mut reordered = serde_json::Map::new();
    reordered.insert("moves".into(), moves);
    reordered.insert("name".into(), name);
    reordered.extend(fields.clone());
    let saved = load_library(&Value::Object(reordered).to_string()).unwrap().save();
    assert_eq!(saved, load_library(&robots().to_string()).unwrap().save());
}

// ---------- Problems ----------

#[test]
fn the_library_s_own_fields_are_checked() {
    let mut file = robots();
    file.as_object_mut().unwrap().remove("format_version");
    has_problem(&file, "", "`format_version` is missing");
    file["format_version"] = json!(3);
    has_problem(&file, "/format_version", "library file format version 3 isn't supported");
    let mut file = robots();
    file["name"] = json!("Robots");
    has_problem(&file, "/name", "lowercase letters, digits and underscores");
    file.as_object_mut().unwrap().remove("name");
    has_problem(&file, "", "`name` is missing");
    let mut file = robots();
    file["version"] = json!(0);
    has_problem(&file, "/version", "a whole number from 1");
    for id in [json!("robots"), json!("0123456789ABCDEF0123456789ABCDEF"), json!("0123456789abcdef"), json!(7), json!(null)] {
        let mut file = robots();
        file["id"] = id;
        has_problem(&file, "/id", "32 hexadecimal digits");
        assert!(!validator().is_valid(&file), "the schema refuses it too: {file}");
    }
    let mut file = robots();
    file.as_object_mut().unwrap().remove("id");
    assert_eq!(load_library(&file.to_string()).expect("a library published before ids").id, None);
    let mut file = robots();
    file["libraries"]["robots"] = json!(1);
    has_problem(&file, "/libraries/robots", "a library can't build on itself");
    let mut file = robots();
    file["libraries"]["conveyors"] = json!({ "version": 3, "kept": [2] });
    has_problem(&file, "/libraries/conveyors", "a library pins one version of each library it builds on, such as {\"conveyors\": 3}: keeping or using other versions is a model's choice");
    let mut file = robots();
    file["seed"] = json!(1);
    has_problem(&file, "/seed", "unknown field `seed` in a library file");
}

#[test]
fn a_library_never_refines_a_built_in_class() {
    let mut file = robots();
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Station", "attributes": { "process_time": "5" } }));
    has_problem(&file, "/classes/4/name", "a library never refines a built-in class");
    file["classes"][4]["parent"] = json!("Station");
    let found = problems(&file);
    assert!(found.iter().any(|problem| problem.pointer == "/classes/4/name" && problem.message.contains("a library never refines")), "{found:#?}");
    assert!(!found.iter().any(|problem| problem.message.contains("this model's own values")), "said the library's way: {found:#?}");
    let mut file = robots();
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Painting/Station" }));
    has_problem(&file, "/classes/4", "a class in a folder never refines the built-in class `Station`");
}

#[test]
fn a_class_derives_from_its_own_a_built_in_or_one_of_a_library_it_builds_on() {
    let mut file = robots();
    file["classes"][1]["parent"] = json!("Welding/Robot cel");
    has_problem(&file, "/classes/1/parent", "unknown class `Welding/Robot cel` (did you mean `Welding/Robot cell`?)");
    let mut file = robots();
    file["classes"][2]["parent"] = json!("pallets/Pallet");
    has_problem(&file, "/classes/2/parent", "unknown class `pallets/Pallet`");
    // A class of a library it builds on is checked where a model uses both: here only its name.
    let mut file = robots();
    file["classes"][3]["attributes"] = json!({ "speed": 0.5 });
    load_library(&file.to_string()).expect("a class of conveyors' Belt, whose attributes a model using both checks");
    // Its own classes' attributes suit the built-in at the root of their chain.
    let mut file = robots();
    file["classes"][0]["attributes"]["speed"] = json!(0.5);
    has_problem(&file, "/classes/0/attributes/speed", "a Station has no attribute `speed`");
}

#[test]
fn paths_and_folders_follow_the_model_file_s_rules_and_none_at_the_root_is_named_like_a_dependency() {
    let mut file = robots();
    file["classes"][1]["name"] = json!("Welding//Fast cell");
    has_problem(&file, "/classes/1/name", "has an empty part");
    let mut file = robots();
    file["classes"][1]["name"] = json!("conveyors/Fast cell");
    has_problem(&file, "/classes/1/name", "this library builds on the library `conveyors`");
    let mut file = robots();
    file["folders"] = json!(["conveyors"]);
    has_problem(&file, "/folders/0", "this library builds on the library `conveyors`");
    let mut file = robots();
    file["folders"] = json!(["Welding/Robot cell"]);
    has_problem(&file, "/folders/0", "a class and a folder can't share a path");
}

#[test]
fn its_code_is_one_module_named_like_the_library() {
    let mut file = robots();
    file["code"] = json!(["cells"]);
    has_problem(&file, "/code/0", "a library's code module is named like the library, `robots`, which models and other libraries call as `robots.<function>`");
    file["code"] = json!(["robots", "cells", "Cells", 3]);
    has_problem(&file, "/code/1", "a library holds one code module for now, `robots`");
    has_problem(&file, "/code/2", "a code module's name is lowercase letters");
    has_problem(&file, "/code/3", "a code module's name is lowercase letters");
}

#[test]
fn moves_lead_from_a_path_gone_to_a_class_of_this_version() {
    let mut file = robots();
    file["moves"] = json!([
        { "from": "Robot cell", "to": "Welding/Robot cell" },
        { "from": "Arm", "to": "Welding/Arm" },
        { "from": "Welding/Fast cell", "to": "Welding/Robot cell" },
        { "from": "Robot cell", "to": "Welding/Fast cell" },
        { "from": "Feeder", "to": "Feeder" },
        { "from": "Old//Feeder", "to": "Welding/Feeder" },
        { "from": "Pallet" },
        { "to": "Welding/Feeder", "via": "x" }
    ]);
    has_problem(&file, "/moves/1/to", "no class of this version is called `Welding/Arm`");
    has_problem(&file, "/moves/2/from", "`Welding/Fast cell` is still a class of this version");
    has_problem(&file, "/moves/3/from", "move 0 already moves `Robot cell`");
    has_problem(&file, "/moves/4", "`Feeder` moves nowhere");
    has_problem(&file, "/moves/5/from", "has an empty part");
    has_problem(&file, "/moves/6", "`to` is missing");
    has_problem(&file, "/moves/7/via", "unknown field `via` in a move");
    has_problem(&file, "/moves/7", "`from` is missing");
    let mut file = robots();
    file["version"] = json!(1);
    has_problem(&file, "/moves/0", "version 1 has no version before it");
}

#[test]
fn a_library_built_in_code_is_checked_as_a_file_would_be() {
    let mut library = load_library(&robots().to_string()).unwrap();
    library.classes[1].parent = "Nothing".into();
    let found = library.check();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].pointer, "/classes/1/parent");
}

// ---------- The schema ----------

#[test]
#[ignore = "writes models/library-file.schema.json: run it after changing the library format"]
fn write_the_library_schema_file() {
    std::fs::write(SCHEMA_FILE, library_schema_text()).unwrap();
}

#[test]
fn the_committed_library_schema_is_the_generated_one() {
    let committed = std::fs::read_to_string(SCHEMA_FILE).expect("models/library-file.schema.json exists").replace("\r\n", "\n");
    assert!(
        committed == library_schema_text(),
        "models/library-file.schema.json is out of date: run `cargo test -p crabsim-model --test library_file -- --ignored write_the_library_schema_file`"
    );
}

#[test]
fn every_library_the_reader_accepts_passes_the_schema() {
    let plain = json!({ "format_version": 1, "name": "tools", "version": 1 });
    for file in [robots(), plain] {
        assert!(load_library(&file.to_string()).is_ok(), "the reader accepts {file}");
        let errors: Vec<String> = validator().iter_errors(&file).map(|error| format!("{} at {}", error, error.instance_path())).collect();
        assert!(errors.is_empty(), "{errors:#?}");
    }
}

#[test]
fn shape_mistakes_fail_the_schema_as_well_as_the_reader() {
    let mistakes: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("an unknown field", Box::new(|file| file["seed"] = json!(3))),
        ("another format version", Box::new(|file| file["format_version"] = json!(3))),
        ("a name in capitals", Box::new(|file| file["name"] = json!("Robots"))),
        ("a version of 0", Box::new(|file| file["version"] = json!(0))),
        ("a dependency's version of 0", Box::new(|file| file["libraries"]["conveyors"] = json!(0))),
        ("a folder that isn't a path", Box::new(|file| file["folders"] = json!(["Painting/"]))),
        ("a class's path holding `@`", Box::new(|file| file["classes"][1]["name"] = json!("Welding/Fast@cell"))),
        ("a module's name in capitals", Box::new(|file| file["code"] = json!(["Robots"]))),
        ("a move without its end", Box::new(|file| { file["moves"][0].as_object_mut().unwrap().remove("to"); })),
        ("a move with a field it doesn't have", Box::new(|file| file["moves"][0]["at"] = json!("1"))),
        ("an unknown attribute", Box::new(|file| file["classes"][1]["attributes"]["proces_time"] = json!({ "default": "10" }))),
    ];
    for (what, change) in mistakes {
        let mut file = robots();
        change(&mut file);
        assert!(load_library(&file.to_string()).is_err(), "the reader refuses {what}");
        assert!(!validator().is_valid(&file), "the schema refuses {what}");
    }
}
