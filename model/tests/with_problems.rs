//! A model with problems, which agents may leave between two changes (ADR 0041, spec issue 353, PR
//! E1): written in the fixed form, renamed in, and drawn, whatever is wrong with it.

use crabsim::{ObjectKind, Side};
use crabsim_model::{fixed_form, fixed_library_form, load, load_library, load_what_can_be_read, load_with_libraries, rename_in_file, rename_in_file_with, LibraryNames, LibraryPlaces, Model, NoKind, NotRenamed, Placeholder, Renamed, Sketch};
use serde_json::{json, Map, Value};

mod common;
use common::valid_files;

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON")
}

/// Every model file in `models/` and every valid file the tests hold, as crabsim saves it.
fn saved_files() -> Vec<String> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");
    let files = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|end| end == "json") && !path.to_string_lossy().ends_with(".schema.json"));
    let mut saved: Vec<String> = files.map(|path| std::fs::read_to_string(path).unwrap()).map(|text| load(&text).unwrap().save()).collect();
    assert!(saved.len() >= 4, "the models folder has its files");
    saved.extend(valid_files().iter().map(|file| load(&file.to_string()).unwrap().save()));
    saved
}

// ---------- The fixed form ----------

/// The same JSON with every object's keys the other way round, except in the tables whose keys
/// are the model's own and stay in the order written.
fn turned_round(value: &Value, key: &str) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(|item| turned_round(item, "")).collect()),
        Value::Object(fields) => {
            let turned = fields.iter().map(|(key, value)| (key.clone(), if key == "with" { value.clone() } else { turned_round(value, key) }));
            let mut turned: Vec<(String, Value)> = turned.collect();
            if key == "attributes" {
                // An attribute of the user's own keeps its place among those after crabsim's.
                let (mut known, own): (Vec<_>, Vec<_>) = turned.into_iter().partition(|(key, _)| key == "mu_attributes" || crabsim_model::Attribute::ALL.iter().any(|attribute| attribute.name() == key));
                known.reverse();
                turned = own.into_iter().chain(known).collect();
            } else if key == "mu_values" {
                // Only the values every MU has: the MU class's own attributes follow in their order.
                let (mut known, own): (Vec<_>, Vec<_>) = turned.into_iter().partition(|(key, _)| ["length", "width", "booking_point", "work_plan"].contains(&key.as_str()));
                known.reverse();
                turned = own.into_iter().chain(known).collect();
            } else if !["on_change", "libraries", "uses", "mu_attributes", "own_attributes", "versions", "enums"].contains(&key) {
                turned.reverse();
            }
            Value::Object(turned.into_iter().collect())
        }
        other => other.clone(),
    }
}

#[test]
fn a_saved_model_is_in_its_fixed_form() {
    for saved in saved_files() {
        assert_eq!(fixed_form(parsed(&saved)), saved);
    }
}

#[test]
fn keys_and_connections_in_any_order_come_out_as_a_save_writes_them() {
    for saved in saved_files() {
        let mut file = turned_round(&parsed(&saved), "");
        if let Some(connections) = file.get_mut("connections").and_then(Value::as_array_mut) {
            connections.reverse();
        }
        assert_ne!(file.to_string(), parsed(&saved).to_string());
        assert_eq!(fixed_form(file), saved);
    }
}

#[test]
fn the_fixed_form_keeps_unknown_keys_after_the_known_ones_and_every_value_as_it_is() {
    let file = json!({
        "zeal": 1,
        "instances": [
            { "colour": "red", "attributes": { "speeed": 2, "process_time": "90", "dimensions": 3 }, "class": "Station", "area": 4, "name": "B" },
            { "class": 7, "name": "A" },
            "not an instance"
        ],
        "apple": null,
        "connections": [
            { "to": "B", "from": "Gone", "exit": 1, "entrance": 1 },
            { "to": "B", "from": "A", "exit": "two", "entrance": 1 },
            17,
            { "why": "?", "to": "B", "from": "A", "exit": 3, "entrance": 1 },
            { "to": "A", "from": "B", "exit": 1, "entrance": 1 }
        ],
        "folders": ["Z", "A"],
        "format_version": 3
    });
    let fixed = json!({
        "format_version": 3,
        "folders": ["Z", "A"],
        "instances": [
            { "name": "B", "class": "Station", "attributes": { "process_time": "90", "dimensions": 3, "speeed": 2 }, "colour": "red", "area": 4 },
            { "name": "A", "class": 7 },
            "not an instance"
        ],
        "connections": [
            { "from": "B", "to": "A", "exit": 1, "entrance": 1 },
            { "from": "A", "to": "B", "exit": 3, "entrance": 1, "why": "?" },
            { "from": "A", "to": "B", "exit": "two", "entrance": 1 },
            17,
            { "from": "Gone", "to": "B", "exit": 1, "entrance": 1 }
        ],
        "zeal": 1,
        "apple": null
    });
    assert_eq!(fixed_form(file), format!("{}\n", serde_json::to_string_pretty(&fixed).unwrap()));
    assert_eq!(fixed_form(json!(["no", "file"])), "[\n  \"no\",\n  \"file\"\n]\n");
}

#[test]
fn a_librarys_fixed_form_is_its_save_too() {
    let library = json!({
        "format_version": 1, "name": "robots", "version": 2, "description": "cells", "libraries": { "conveyors": 3 }, "folders": ["Painting"],
        "classes": [{ "name": "Welding/Cell", "parent": "Station", "attributes": { "process_time": "00:00:40", "dimensions": { "length": 2.0, "width": 1.0, "height": 1.0 } } }],
        "code": ["robots"], "moves": [{ "from": "Cell", "to": "Welding/Cell" }]
    });
    let saved = load_library(&library.to_string()).unwrap().save();
    assert_eq!(fixed_library_form(parsed(&saved)), saved);
    assert_eq!(fixed_library_form(turned_round(&parsed(&saved), "")), saved);
}

// ---------- Renaming ----------

#[test]
fn renaming_a_class_in_a_file_does_what_renaming_it_in_a_model_does() {
    for saved in saved_files() {
        let model = load(&saved).unwrap();
        for class in model.classes.iter().filter(|class| !class.refines_built_in()) {
            let (mut file, mut renamed) = (parsed(&saved), model.clone());
            assert_eq!(rename_in_file(&mut file, Renamed::Class, &class.name, "New/Name of it"), []);
            renamed.rename_class(&class.name, "New/Name of it");
            assert_eq!(fixed_form(file), renamed.save(), "{}", class.name);
        }
    }
}

/// A library's cell, which is given objects as `partner` and in the rows of `times`, and its part,
/// given the object that is to finish it.
fn robots() -> Value {
    json!({
        "format_version": 2, "name": "robots", "version": 1,
        "classes": [
            { "name": "Cell", "parent": "Station", "attributes": { "process_time": "4", "own_attributes": {
                "partner": { "type": "Object" },
                "times": { "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "For", "type": "Class" }, { "name": "Time", "type": "Time" }] }
            } } },
            { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "finished_at": { "type": "Object" } } } }
        ]
    })
}

/// A model using it whose own classes `Press` and `Door` each have an instance of the same name,
/// each named wherever a file can.
fn shared_names() -> Value {
    json!({
        "format_version": 5, "libraries": { "robots": 1 },
        "classes": [
            { "name": "Press", "parent": "robots/Cell", "attributes": { "partner": "Press" } },
            { "name": "Door", "parent": "robots/Part", "attributes": { "finished_at": "Press", "work_plan": [{ "at": "Press" }, { "at": "Out" }], "own_attributes": { "made_at": { "type": "Object<Press>", "default": "Press" } } } },
            { "name": "Cells/Big press", "parent": "Press", "attributes": { "own_attributes": { "spare": { "type": "Object<Press>" } } } }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10", "mu_class": "Door", "mu_values": { "finished_at": "Press", "work_plan": [{ "at": "Door" }, { "at": "Out" }] },
                "distribution": { "rules": ["when class = Door and mu.finished_at = Press then to Press", "when destination = Press then to Door", "when step = Door then to Door"], "default": { "by_destination": { "then": "round_robin" } } } } },
            { "name": "Press", "class": "Press", "attributes": { "detour": "Door", "partner": "Door", "times": [["Press", "Press", "8s"], ["Door", "Door", "9s"]] } },
            { "name": "Door", "class": "Cells/Big press", "attributes": { "partner": "Press", "spare": "Press", "process_time": { "rules": ["when class = Door and this.partner = Press then 5s"], "default": "4" } } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press", "exit": 1, "entrance": 1 }, { "from": "In", "to": "Door", "exit": 2, "entrance": 1 },
            { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "Press", "to": "Door", "exit": 2, "entrance": 2 }, { "from": "Door", "to": "Out", "exit": 1, "entrance": 2 }
        ],
        "scenarios": [{ "name": "Swapped", "changes": [
            { "classes": ["Press"], "except": { "objects": ["Press"] }, "attribute": "partner", "value": "Press" },
            { "objects": ["Door"], "attribute": "spare", "value": "Press" },
            { "objects": ["Press"], "attribute": "detour", "value": "Door" },
            { "objects": ["In"], "attribute": "mu_class", "value": "Door" }
        ] }],
        "expectations": [
            { "id": "e1", "text": "Door.partner now = Press", "scenarios": ["Swapped"] },
            { "id": "e2", "text": "every Press.mus always <= 3", "scenarios": ["Swapped"] },
            { "id": "e3", "text": "Press.entering_mu.class = Door", "scenarios": ["Swapped"] }
        ],
        "requests": [{ "id": "r1", "reason": "try", "agent": "claude", "drafts": [{ "id": "e4", "text": "Press.partner now = Door", "scenarios": ["Swapped"] }] }]
    })
}

/// Its places: a project's folder holding the library.
fn with_robots(name: &str) -> LibraryPlaces {
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("renames-{name}"));
    std::fs::create_dir_all(folder.join("libraries/robots/v1")).unwrap();
    std::fs::write(folder.join("libraries/robots/v1/library.json"), robots().to_string()).unwrap();
    LibraryPlaces::new(&folder)
}

#[test]
fn both_ways_of_renaming_a_class_agree_with_a_library_and_names_shared_with_instances() {
    let places = with_robots("class");
    let model = load_with_libraries(&shared_names().to_string(), &places).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let saved = model.save();
    for class in ["Press", "Door", "Cells/Big press"] {
        let (mut file, mut renamed) = (parsed(&saved), model.clone());
        assert_eq!(rename_in_file_with(&mut file, Renamed::Class, class, "New/Name of it", &model.library_names()), []);
        renamed.rename_class(class, "New/Name of it");
        let file = fixed_form(file);
        assert_eq!(file, renamed.save(), "{class}");
        load_with_libraries(&file, &places).unwrap_or_else(|problems| panic!("{class}: {problems:#?}"));
        // What holds an object names the instance still, which kept its name.
        let file = parsed(&file);
        let attributes = |instance: usize| &file["instances"][instance]["attributes"];
        assert_eq!((&attributes(2)["partner"], &attributes(2)["spare"], &attributes(0)["mu_values"]["finished_at"]), (&json!("Press"), &json!("Press"), &json!("Press")), "{class}");
        assert_eq!((&file["scenarios"][0]["changes"][0]["value"], &file["expectations"][0]["text"]), (&json!("Press"), &json!("Door.partner now = Press")), "{class}");
        assert_eq!((&attributes(1)["times"][0][0], &attributes(1)["times"][1][0]), (&json!("Press"), &json!("Door")), "{class}");
    }
}

#[test]
fn renaming_an_instance_leaves_a_class_of_its_name_and_reaches_what_a_library_declares() {
    let places = with_robots("instance");
    let model = load_with_libraries(&shared_names().to_string(), &places).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let saved = model.save();
    for (index, name) in [(1, "Press"), (2, "Door")] {
        let mut file = parsed(&saved);
        assert_eq!(rename_in_file_with(&mut file, Renamed::Instance, name, "New name", &model.library_names()), []);
        let renamed = fixed_form(file.clone());
        let read = load_with_libraries(&renamed, &places).unwrap_or_else(|problems| panic!("{name}: {problems:#?}"));
        assert_eq!(read.save(), renamed, "{name}");
        assert_eq!((read.instances[index].name.as_str(), &read.instances[index].class), ("New name", &model.instances[index].class));
        let partner = if name == "Press" { &file["instances"][2] } else { &file["instances"][1] };
        assert_eq!(partner["attributes"]["partner"], "New name");
        rename_in_file_with(&mut file, Renamed::Instance, "New name", name, &model.library_names());
        assert_eq!(fixed_form(file), saved, "{name} renamed and back");
    }
}

#[test]
fn renaming_an_instance_carries_into_everything_naming_it() {
    // The one module whose functions are given objects.
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("renames-code");
    std::fs::create_dir_all(folder.join("code")).unwrap();
    std::fs::copy(crabsim_model::crabsim_code::testing::routing(), folder.join("code/routing.wasm")).unwrap();
    for saved in saved_files() {
        let model = load(&saved).unwrap();
        let names = LibraryNames { code: Some(model.code_files(&folder, None)), ..model.library_names() };
        for instance in model.instances {
            let mut file = parsed(&saved);
            assert_eq!(rename_in_file_with(&mut file, Renamed::Instance, &instance.name, "New name", &names), []);
            let renamed = fixed_form(file.clone());
            assert_eq!(load(&renamed).map(|model| model.save()).as_deref(), Ok(renamed.as_str()), "{} renamed", instance.name);
            rename_in_file_with(&mut file, Renamed::Instance, "New name", &instance.name, &names);
            assert_eq!(fixed_form(file), saved, "{} renamed and back", instance.name);
        }
    }
    // The Drains a weighted distribution counts are named by it, which only a warning would say.
    let mut file = json!({ "instances": [{ "name": "In", "class": "Source", "attributes": { "distribution": { "by_destination": { "then": { "weighted": { "by": "capacity", "drains": ["Out", "Else"] } } } } } }, { "name": "Out", "class": "Drain" }] });
    rename_in_file(&mut file, Renamed::Instance, "Out", "Shipping");
    assert_eq!(file["instances"][0]["attributes"]["distribution"]["by_destination"]["then"]["weighted"]["drains"], json!(["Shipping", "Else"]));
}

#[test]
fn a_rename_gives_back_the_lines_naming_it_that_it_cant_read() {
    let mut file = json!({
        "instances": [
            { "name": "Mill 1", "class": "Mill" },
            { "name": "Split", "class": "Station", "attributes": {
                "distribution": { "code": { "function": "a.b" }, "default": { "rules": ["when class = Frame then to Mill 1", "when class is Frame then to Mill  1", "whenever then to Mill 12"] } },
                "process_time": { "rules": ["when step = Mill 1 then soon", 3], "default": "20" } } }
        ],
        "connections": [{ "from": "Split", "to": "Mill 1" }, "Mill 1"],
        "requests": [
            { "id": "r1", "drafts": [{ "text": "Mill 1.mus alwys <= 3" }, { "removes": "Mill 1" }], "state": "waiting" },
            { "id": "r2", "drafts": [{ "text": "Mill 1.mus alwys <= 3" }], "state": "accepted" }
        ],
        "expectations": [{ "text": "Mill 1.mus always <= 3" }, { "text": "Split and nothing" }, { "text": "Mill 1" }]
    });
    let not_renamed = rename_in_file(&mut file, Renamed::Instance, "Mill 1", "Press");
    let line = |pointer: &str, text: &str| NotRenamed { pointer: pointer.into(), text: text.into() };
    assert_eq!(not_renamed, [
        line("/instances/1/attributes/distribution/default/rules/1", "when class is Frame then to Mill  1"),
        line("/instances/1/attributes/process_time/rules/0", "when step = Mill 1 then soon"),
        line("/requests/0/drafts/0/text", "Mill 1.mus alwys <= 3"),
        line("/expectations/2/text", "Mill 1"),
    ]);
    assert!(not_renamed.iter().all(|line| file.pointer(&line.pointer).unwrap() == line.text.as_str()), "each is where it says, as it was");
    assert_eq!(file["instances"][0]["name"], "Press");
    assert_eq!(file["instances"][1]["attributes"]["distribution"]["default"]["rules"][0], "when class = Frame then to Press");
    assert_eq!(file["connections"], json!([{ "from": "Split", "to": "Press" }, "Mill 1"]));
    assert_eq!(file["expectations"][0]["text"], "Press.mus always <= 3");
}

#[test]
fn of_two_things_with_one_name_the_first_is_renamed_with_what_names_it() {
    let mut file = json!({ "instances": [{ "name": "A" }, { "name": "A" }], "connections": [{ "from": "A", "to": "B" }] });
    rename_in_file(&mut file, Renamed::Instance, "A", "C");
    assert_eq!(file, json!({ "instances": [{ "name": "C" }, { "name": "A" }], "connections": [{ "from": "C", "to": "B" }] }));
}

#[test]
fn renaming_a_folder_moves_everything_in_it() {
    let file = json!({
        "classes": [
            { "name": "Welding/Cell", "parent": "Station" },
            { "name": "Welding/Old/Cell", "parent": "Welding/Cell" },
            { "name": "Weldings/Cell", "parent": "Welding/Gone" }
        ],
        "folders": ["Welding", "Welding/Empty", "Paint"],
        "instances": [{ "name": "W", "class": "Welding/Old/Cell", "attributes": { "detour": "Welding/Cell" } }],
        "expectations": [{ "text": "every Welding/Cell.mus always <= 1" }, { "text": "every Welding/Old/Cell.mus always <= 1" }, { "text": "every Welding/Cell mus" }, { "text": "every Weldings/Cell mus" }]
    });
    let mut moved = file.clone();
    let not_renamed = rename_in_file(&mut moved, Renamed::Folder, "Welding", "Welding/Old");
    assert_eq!(not_renamed, [NotRenamed { pointer: "/expectations/2/text".into(), text: "every Welding/Cell mus".into() }]);
    assert_eq!(moved["classes"], json!([
        { "name": "Welding/Old/Cell", "parent": "Station" },
        { "name": "Welding/Old/Old/Cell", "parent": "Welding/Old/Cell" },
        { "name": "Weldings/Cell", "parent": "Welding/Gone" }
    ]));
    assert_eq!(moved["folders"], json!(["Welding/Old", "Welding/Old/Empty", "Paint"]));
    assert_eq!(moved["instances"], json!([{ "name": "W", "class": "Welding/Old/Old/Cell", "attributes": { "detour": "Welding/Old/Cell" } }]));
    assert_eq!(moved["expectations"][0]["text"], "every Welding/Old/Cell.mus always <= 1");
    assert_eq!(moved["expectations"][1]["text"], "every Welding/Old/Old/Cell.mus always <= 1");
    rename_in_file(&mut moved, Renamed::Folder, "Welding/Old", "Welding");
    assert_eq!(moved, file);
}

// ---------- The sketch ----------

/// Asks of a sketch everything a view asks of a description and its model, checking that each
/// object can be drawn.
fn draw(model: &Model) -> Sketch {
    let sketch = model.sketch();
    let description = &sketch.description;
    assert_eq!(description.object_count() as usize, model.instances.len(), "one object per instance");
    for id in 0..description.object_count() {
        let size = description.dimensions(id);
        assert!([size.length, size.width, size.height].iter().all(|metres| metres.is_finite() && *metres > 0.0) && size.rotation_degrees.is_finite(), "{size:?}");
        assert!(description.position(id).is_none_or(|at| at.x.is_finite() && at.y.is_finite() && at.z.is_finite()));
        assert!(description.name(id).is_none_or(|name| name == model.instances[id as usize].name));
        for &to in description.successors(id) {
            let (from_side, to_side) = description.connection_sides(id, to);
            assert!(sketch.connections.iter().any(|c| (c.from, c.to, c.from_side, c.to_side) == (id, to, from_side, to_side)));
        }
        let _ = (description.kind(id), description.stream(id), description.indexing(id), description.ranking(id));
        let _ = (model.drawing(id as usize), model.end_fits(id as usize));
    }
    sketch
}

#[test]
fn a_model_without_problems_is_sketched_as_it_is_built() {
    for saved in saved_files() {
        let model = load(&saved).unwrap();
        let (sketch, built) = (draw(&model), model.to_description());
        assert_eq!(sketch.placeholders, []);
        assert_eq!(sketch.connections.len(), model.connections.len());
        for id in 0..built.object_count() {
            let sketched = &sketch.description;
            let name = built.name(id);
            assert_eq!(sketched.name(id), name);
            assert_eq!(sketched.kind(id), built.kind(id), "{name:?}");
            assert_eq!(sketched.position(id), built.position(id), "{name:?}");
            assert_eq!(sketched.dimensions(id), built.dimensions(id), "{name:?}");
            assert_eq!(sketched.stream(id), built.stream(id), "{name:?}");
            assert_eq!(sketched.successors(id), built.successors(id), "{name:?}");
            assert_eq!(sketched.ranking(id), built.ranking(id), "{name:?}");
            let table = |description: &crabsim::ModelDescription| description.indexing(id).map(|table| (table.times.len(), table.load, table.unload));
            assert_eq!(table(sketched), table(&built), "{name:?}");
            for &to in built.successors(id) {
                assert_eq!(sketched.connection_sides(id, to), built.connection_sides(id, to), "{name:?}");
            }
        }
    }
}

#[test]
fn an_instance_whose_class_cant_be_worked_out_is_a_placeholder_saying_why() {
    let text = json!({
        "format_version": 3,
        "classes": [
            { "name": "Fast mill", "parent": "Mill" },
            { "name": "Round", "parent": "About" }, { "name": "About", "parent": "Round" },
            { "name": "Pallet", "parent": "MU" }
        ],
        "instances": [
            { "name": "In", "class": "Source" },
            { "name": "M1", "class": "Mill", "position": { "x": 3, "y": 4 } },
            { "name": "M2", "class": "Fast mill" },
            { "name": "R", "class": "Round" },
            { "name": "P", "class": "Pallet" },
            { "class": 3 },
            { "name": "Belt", "class": "Conveyor", "attributes": { "path": [{ "straight": -2 }], "speed": 0, "width": "wide" } }
        ],
        "connections": [{ "from": "In", "to": "M1", "exit": 1, "entrance": 1 }, { "from": "M1", "to": "Belt", "exit": 1, "entrance": 1 }, { "from": "Belt", "to": "Gone", "exit": 1, "entrance": 1 }]
    });
    let (model, problems) = load_what_can_be_read(&text.to_string());
    assert!(!problems.is_empty());
    let sketch = draw(&model);
    let placeholder = |id: u32, why: NoKind| Placeholder { id, why };
    assert_eq!(sketch.placeholders, [
        placeholder(1, NoKind::Missing("Mill".into())),
        placeholder(2, NoKind::Missing("Mill".into())),
        placeholder(3, NoKind::Circle("Round".into())),
        placeholder(4, NoKind::MuClass("Pallet".into())),
        placeholder(5, NoKind::NoClass),
    ]);
    let description = &sketch.description;
    assert_eq!(description.position(1).map(|at| (at.x, at.y)), Some((3.0, 4.0)));
    assert_eq!(description.kind(1), ObjectKind::Station);
    assert_eq!(description.name(5), None, "for a view to call by its kind and id");
    assert_eq!(description.kind(6), ObjectKind::Conveyor);
    assert_eq!((description.successors(0), description.successors(1), description.successors(6)), (&[1][..], &[6][..], &[][..]));
    assert_eq!(sketch.connections.iter().map(|c| c.place).collect::<Vec<_>>(), [0, 1], "the one to an instance that isn't there is left out");
}

#[test]
fn connections_no_run_can_have_are_sketched_all_the_same() {
    let text = json!({
        "format_version": 3,
        "instances": [
            { "name": "In", "class": "Source" }, { "name": "Cross", "class": "CrossConveyor" }, { "name": "Mill", "class": "Station" },
            { "name": "Out", "class": "Drain" }, { "name": "Mill", "class": "Buffer" }
        ],
        "connections": [
            { "from": "In", "to": "Cross", "exit": 1, "entrance": 1 },
            { "from": "Cross", "to": "Mill", "exit": 2, "entrance": 1, "from_side": "left" },
            { "from": "Cross", "to": "Out", "exit": 1, "entrance": 1, "from_side": "front" },
            { "from": "Cross", "to": "Out", "exit": 3, "entrance": 1, "from_side": "right" },
            { "from": "Mill", "to": "Cross", "exit": 1, "entrance": 2, "from_side": "back", "to_side": "left" },
            { "from": "Mill", "to": "Mill", "exit": 2, "entrance": 2 },
            { "from": "Out", "to": "In", "exit": 1, "entrance": 1 },
            { "from": "Out", "to": "Mill", "exit": 2, "entrance": 3 }
        ]
    });
    let (model, _) = load_what_can_be_read(&text.to_string());
    let sketch = draw(&model);
    let drawn: Vec<(usize, u32, u32, Option<Side>, Option<Side>)> = sketch.connections.iter().map(|c| (c.place, c.from, c.to, c.from_side, c.to_side)).collect();
    assert_eq!(drawn, [
        (0, 0, 1, None, None),
        (2, 1, 3, Some(Side::Front), None),
        (1, 1, 2, Some(Side::Left), None),
        (3, 1, 3, Some(Side::Right), None),
        (4, 2, 1, None, Some(Side::Left)),
        (5, 2, 2, None, None),
        (6, 3, 0, None, None),
        (7, 3, 2, None, None),
    ]);
    // The description holds those a run could have.
    let successors: Vec<&[u32]> = (0..5).map(|id| sketch.description.successors(id)).collect();
    assert_eq!(successors, [&[][..], &[3, 2], &[], &[], &[]]);
}

// ---------- Anything at all ----------

/// Every place in `value` as a JSON Pointer.
fn places(value: &Value, at: &str, into: &mut Vec<String>) {
    into.push(at.to_string());
    match value {
        Value::Array(items) => items.iter().enumerate().for_each(|(index, item)| places(item, &format!("{at}/{index}"), into)),
        Value::Object(fields) => fields.iter().for_each(|(key, value)| places(value, &format!("{at}/{}", key.replace('~', "~0").replace('/', "~1")), into)),
        _ => {}
    }
}

/// `value` with what is at `pointer` taken out.
fn without(value: &Value, pointer: &str) -> Value {
    let mut value = value.clone();
    let (above, last) = pointer.rsplit_once('/').unwrap_or(("", ""));
    match value.pointer_mut(above) {
        Some(Value::Array(items)) => drop(items.remove(last.parse().unwrap())),
        Some(Value::Object(fields)) => drop(fields.shift_remove(&last.replace("~1", "/").replace("~0", "~"))),
        _ => {}
    }
    value
}

/// The lists the fixed form sorts put aside, to compare the rest.
fn content(mut file: Value) -> (Value, Vec<String>) {
    let mut connections: Vec<String> = Vec::new();
    if let Some(list) = file.get_mut("connections").and_then(Value::as_array_mut) {
        // By content whatever the order of keys.
        let sorted = |value: &Value| match value {
            Value::Object(fields) => {
                let mut fields: Vec<_> = fields.clone().into_iter().collect();
                fields.sort_by(|(a, _), (b, _)| a.cmp(b));
                Value::Object(fields.into_iter().collect::<Map<String, Value>>()).to_string()
            }
            other => other.to_string(),
        };
        connections = std::mem::take(list).iter().map(sorted).collect();
        connections.sort();
    }
    (file, connections)
}

/// Whatever one value of a file is replaced by, or without it, the file has a fixed form of the
/// same content, can be renamed in and be drawn: none of it panics.
#[test]
fn any_one_value_wrong_leaves_a_file_that_can_be_written_renamed_in_and_drawn() {
    let wrong = [Value::Null, json!("x"), json!(-1), json!(0), json!(1e300), json!({}), json!([null, 3])];
    let mut broken: Vec<Value> = Vec::new();
    for file in valid_files() {
        let mut at = Vec::new();
        places(&file, "", &mut at);
        for (place, pointer) in at.into_iter().enumerate() {
            // Three of them at each place in turn, which keeps the test to seconds.
            broken.extend((0..3).map(|turn| &wrong[(place + 2 * turn) % wrong.len()]).map(|value| {
                let mut file = file.clone();
                *file.pointer_mut(&pointer).unwrap() = value.clone();
                file
            }));
            broken.push(without(&file, &pointer));
        }
    }
    let threads = std::thread::available_parallelism().map_or(4, |cores| cores.get());
    std::thread::scope(|scope| {
        for part in broken.chunks(broken.len().div_ceil(threads)) {
            scope.spawn(move || {
                for file in part {
                    let fixed = fixed_form(file.clone());
                    let again = parsed(&fixed);
                    assert_eq!(content(again.clone()), content(file.clone()));
                    assert_eq!(fixed_form(again), fixed, "the fixed form stays as it is");
                    let (model, _) = load_what_can_be_read(&fixed);
                    draw(&model);
                    for what in [Renamed::Instance, Renamed::Class, Renamed::Folder] {
                        rename_in_file(&mut file.clone(), what, if what == Renamed::Folder { "Welding" } else { "Mill" }, "Something else");
                    }
                }
            });
        }
    });
    assert!(broken.len() > 2_000, "{} broken files", broken.len());
}
