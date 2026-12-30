//! Models using libraries (ADR 0040, spec issue 339, PR M3): each pinned version and the ones it
//! builds on found in the project's `libraries/` or an installed root, their classes linked
//! under the library's name and never saved, a cycle and a missing version refused at the model's
//! `libraries` entry, a library class's problems pointing there, upgrading by recorded moves,
//! copying a class into the model, and phase 4's code libraries read in.

use crabsim::{ModelDescription, Recording, SimTime, SimulationRun};
use crabsim_model::{load, load_with_libraries, load_with_libraries_what_can_be_read, LibraryPlaces, LibraryRefused, MeetingAnswer, MeetingChoice, MeetingVersion, Model, Problem, VersionsMeeting};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A project's folder of its own, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-libraries-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn library(&self, root: &str, file: Value) {
        let (name, version) = (file["name"].as_str().unwrap().to_string(), file["version"].as_u64().unwrap());
        self.write(&format!("{root}/{name}/v{version}/library.json"), &file.to_string());
    }

    fn places(&self) -> LibraryPlaces {
        LibraryPlaces::new(&self.0)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn conveyors(version: u32) -> Value {
    json!({
        "format_version": 1, "name": "conveyors", "version": version,
        "classes": [{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }]
    })
}

/// Robots 2 on conveyors 3: a robot cell whose time is by pallet, a faster cell of it, and a
/// fixture pallet planned through robot cells.
fn robots() -> Value {
    json!({
        "format_version": 1, "name": "robots", "version": 2,
        "libraries": { "conveyors": 3 },
        "classes": [
            { "name": "Welding/Robot cell", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Welding/Fixture pallet then 50s"], "default": "40" } } },
            { "name": "Welding/Fast cell", "parent": "Welding/Robot cell", "attributes": { "capacity": 2 } },
            { "name": "Welding/Fixture pallet", "parent": "conveyors/Pallet", "attributes": { "work_plan": [{ "at": "Welding/Robot cell" }, { "at": "Shipping" }] } }
        ]
    })
}

/// A Source of fixture pallets into Weld 1, of the model's own cell derived from the library's,
/// into Shipping.
fn line() -> Value {
    json!({
        "format_version": 3,
        "classes": [{ "name": "Cells/My cell", "parent": "robots/Welding/Robot cell", "attributes": { "description": "ours" } }],
        "instances": [
            { "name": "Pallets", "class": "Source", "stream": 0, "attributes": { "interval": "60", "mu_class": "robots/Welding/Fixture pallet" } },
            { "name": "Weld 1", "class": "Cells/My cell", "stream": 1 },
            { "name": "Shipping", "class": "Drain", "stream": 2 }
        ],
        "connections": [
            { "from": "Pallets", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Weld 1", "to": "Shipping", "exit": 1, "entrance": 1 }
        ],
        "libraries": { "robots": 2 },
        "expectations": [
            { "id": "busy", "text": "every robots/Welding/Robot cell.working_share since start <= 100%" },
            { "id": "pallets", "text": "Weld 1.entering_mu.class = robots/Welding/Fixture pallet" }
        ]
    })
}

/// The robots and conveyors 3 in the project's copies.
fn installed(name: &str) -> Folder {
    let folder = Folder::new(name);
    folder.library("libraries", conveyors(3));
    folder.library("libraries", robots());
    folder
}

fn run_for(description: &ModelDescription, length: SimTime) -> Vec<crabsim::Occurrence> {
    let mut run: SimulationRun = description.build(1);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(length).unwrap());
    occurrences
}

fn problems(model: &Value, places: &LibraryPlaces) -> Vec<Problem> {
    load_with_libraries(&model.to_string(), places).expect_err("a model with problems")
}

#[track_caller]
fn has_problem(found: &[Problem], pointer: &str, part: &str) {
    assert!(found.iter().any(|problem| problem.pointer == pointer && problem.message.contains(part)), "no problem at {pointer} saying {part:?} in {found:#?}");
}

fn names(model: &Model) -> Vec<&str> {
    model.classes.iter().map(|class| class.name.as_str()).collect()
}

// ---------- Linking ----------

#[test]
fn a_library_s_classes_are_linked_under_its_name_and_run_as_the_model_s_own() {
    let folder = installed("link");
    let model = load_with_libraries(&line().to_string(), &folder.places()).expect("a model using robots, which builds on conveyors");
    assert_eq!(names(&model), ["Cells/My cell", "robots/Welding/Robot cell", "robots/Welding/Fast cell", "robots/Welding/Fixture pallet", "conveyors/Pallet"]);
    let cell = model.class("robots/Welding/Robot cell").unwrap();
    assert_eq!(cell.library.as_deref(), Some("robots"));
    assert_eq!(cell.attributes.process_time_rules, Some(vec!["when class = robots/Welding/Fixture pallet then 50s".to_string()]), "its lines name its classes by their paths in the model");
    assert_eq!(model.class("robots/Welding/Fixture pallet").unwrap().parent, "conveyors/Pallet");
    assert_eq!(model.library_of("conveyors/Pallet").unwrap().needed_by.as_deref(), Some("robots"));
    assert_eq!(model.library_of("robots/Welding/Fast cell").unwrap().needed_by, None);
    assert!(model.library_of("Cells/My cell").is_none());
    assert_eq!(model.folders(), ["Cells"], "the model's own folders");

    // Saving writes the model's own: the library is named by `libraries`.
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["classes"], line()["classes"]);
    assert_eq!(saved["libraries"], json!({ "robots": 2 }));

    // The same classes as the model's own run the same.
    let own = json!({
        "format_version": 3,
        "classes": [
            { "name": "Cells/My cell", "parent": "Robot cell", "attributes": { "description": "ours" } },
            { "name": "Robot cell", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Fixture pallet then 50s"], "default": "40" } } },
            { "name": "Fixture pallet", "parent": "Pallet", "attributes": { "work_plan": [{ "at": "Robot cell" }, { "at": "Shipping" }] } },
            { "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }
        ],
        "instances": line()["instances"].clone(),
        "connections": line()["connections"].clone()
    });
    let mut own = own;
    own["instances"][0]["attributes"]["mu_class"] = json!("Fixture pallet");
    let own = load(&own.to_string()).unwrap();
    let length = SimTime::from_secs(3_600);
    let occurrences = run_for(&model.to_description(), length);
    assert!(occurrences.len() > 100);
    assert_eq!(occurrences, run_for(&own.to_description(), length), "a library's classes cost a run nothing");
}

#[test]
fn an_installed_root_is_looked_in_after_the_models_folder() {
    let folder = Folder::new("installed");
    folder.library("home", conveyors(3));
    folder.library("home", robots());
    let places = LibraryPlaces::new(&folder.0).and_installed(folder.0.join("home"));
    assert!(load_with_libraries(&line().to_string(), &places).is_ok());
    // The project's copy comes first.
    let mut changed = robots();
    changed["classes"][0]["attributes"]["process_time"]["default"] = json!("20");
    folder.library("libraries", changed);
    let model = load_with_libraries(&line().to_string(), &places).unwrap();
    assert_eq!(model.class("robots/Welding/Robot cell").unwrap().attributes.process_time, Some(SimTime::from_secs(20)));
    assert_eq!(model.library_of("robots/Welding/Robot cell").unwrap().files.place(), LibraryPlaces::version_folder(&folder.0.join("libraries"), "robots", 2));
}

#[test]
fn a_draft_is_read_in_place_of_the_version_it_started_from() {
    let folder = installed("draft");
    let mut draft = robots();
    draft["classes"][0]["attributes"]["process_time"]["default"] = json!("30");
    folder.write("drafts/robots/library.json", &draft.to_string());
    let places = folder.places().and_draft("robots", folder.0.join("drafts/robots"));
    let model = load_with_libraries(&line().to_string(), &places).unwrap();
    assert_eq!(model.class("robots/Welding/Robot cell").unwrap().attributes.process_time, Some(SimTime::from_secs(30)));
    assert_eq!(model.library_of("robots/Welding/Robot cell").unwrap().files.place(), folder.0.join("drafts/robots"));
    assert_eq!(places.draft("robots", 2), Some(&folder.0.join("drafts/robots").into()));

    // A draft of another version, or not there, is passed over.
    assert_eq!(places.draft("robots", 1), None);
    let elsewhere = folder.places().and_draft("robots", folder.0.join("drafts/none"));
    let model = load_with_libraries(&line().to_string(), &elsewhere).unwrap();
    assert_eq!(model.class("robots/Welding/Robot cell").unwrap().attributes.process_time, Some(SimTime::from_secs(40)));
    assert_eq!(model.library_of("conveyors/Pallet").unwrap().files.place(), LibraryPlaces::version_folder(&folder.0.join("libraries"), "conveyors", 3));

    // A draft with problems is taken all the same, by the name and version it says, and its
    // problems name the draft, not the version it started from.
    let mut broken = robots();
    broken["classes"][1]["attributes"]["capacity"] = json!("many");
    folder.write("drafts/robots/library.json", &broken.to_string());
    let found = problems(&line(), &places);
    has_problem(&found, "/libraries/robots", "the model's draft of library `robots` (drafts/robots) has problems in its library.json");
    broken = robots();
    broken["version"] = json!("2");
    folder.write("drafts/robots/library.json", &broken.to_string());
    has_problem(&problems(&line(), &places), "/libraries/robots", "the model's draft of library `robots`");
    folder.write("drafts/robots/library.json", "{ not json");
    has_problem(&problems(&line(), &places), "/libraries/robots", "the model's draft of library `robots`");
}

// ---------- Problems ----------

#[test]
fn a_version_found_nowhere_is_a_problem_at_the_entry_that_brings_it() {
    let folder = Folder::new("missing");
    has_problem(&problems(&line(), &folder.places()), "/libraries/robots", "library `robots` version 2 isn't installed");
    folder.library("libraries", robots());
    has_problem(&problems(&line(), &folder.places()), "/libraries/robots", "library `conveyors` version 3 isn't installed");
    // A broken library file is one problem, naming its own.
    folder.library("libraries", json!({ "format_version": 1, "name": "conveyors", "version": 3, "classes": [{ "name": "Pallet" }] }));
    has_problem(&problems(&line(), &folder.places()), "/libraries/robots", "library `conveyors` version 3 has problems in its library.json: `parent` is missing at /classes/0");
}

#[test]
fn libraries_building_on_each_other_in_a_circle_are_refused() {
    let folder = installed("circle");
    let mut circular = conveyors(3);
    circular["libraries"] = json!({ "robots": 2 });
    folder.library("libraries", circular);
    has_problem(&problems(&line(), &folder.places()), "/libraries/robots", "the libraries build on each other in a circle: robots → conveyors → robots");
}


#[test]
fn a_library_class_s_problem_in_the_model_points_at_the_entry_that_brings_it() {
    let folder = installed("class-problem");
    let mut broken = robots();
    broken["classes"][0]["attributes"]["process_time"]["rules"][0] = json!("when class = Welding/Fixture palet then 50s");
    folder.library("libraries", broken);
    let found = problems(&line(), &folder.places());
    has_problem(&found, "/libraries/robots", "library `robots` version 2, its class `Welding/Robot cell` at /classes/0/attributes/process_time/rules/0: ");
    has_problem(&found, "/libraries/robots", "for its instance `Weld 1`: `Welding/Fixture palet` isn't an MU class");
}

#[test]
fn the_model_s_own_folder_at_the_root_can_t_be_named_like_a_library_it_uses_or_one_that_brings() {
    let folder = installed("folder-clash");
    let mut file = line();
    file["classes"][0]["name"] = json!("conveyors/My cell");
    file["instances"][1]["class"] = json!("conveyors/My cell");
    has_problem(&problems(&file, &folder.places()), "/classes/0/name", "the model uses the library `conveyors`");
}

#[test]
fn phase_4_s_code_libraries_are_read_in_as_libraries_holding_only_code() {
    let folder = installed("phase-4");
    folder.write("code/lib/sorting/v2.wasm", "not built here");
    let mut file = line();
    file["libraries"] = json!({ "robots": 2, "sorting": 2 });
    let model = load_with_libraries(&file.to_string(), &folder.places()).expect("sorting read in from code/lib");
    let sorting = model.linked.iter().find(|linked| linked.library.name == "sorting").unwrap();
    assert_eq!(sorting.library.code, ["sorting"]);
    assert!(sorting.library.classes.is_empty());
    assert_eq!(sorting.files.place_of(&sorting.wasm_file()), folder.0.join("code/lib/sorting/v2.wasm"));
}

// ---------- Upgrading and copying ----------

#[test]
fn upgrading_rewrites_the_model_s_names_by_the_moves_its_versions_and_their_dependencies_recorded() {
    let folder = installed("upgrade");
    // conveyors 4 moved Pallet into a folder; robots 3 moved its cell into one and builds on it.
    let mut conveyors_4 = conveyors(4);
    conveyors_4["classes"][0]["name"] = json!("Pallets/Pallet");
    conveyors_4["moves"] = json!([{ "from": "Pallet", "to": "Pallets/Pallet" }]);
    folder.library("libraries", conveyors_4);
    let mut robots_3 = robots();
    robots_3["version"] = json!(3);
    robots_3["libraries"] = json!({ "conveyors": 4 });
    robots_3["classes"][0]["name"] = json!("Welding/Robots/Robot cell");
    robots_3["classes"][1]["parent"] = json!("Welding/Robots/Robot cell");
    robots_3["classes"][2]["parent"] = json!("conveyors/Pallets/Pallet");
    robots_3["classes"][2]["attributes"]["work_plan"][0]["at"] = json!("Welding/Robots/Robot cell");
    robots_3["moves"] = json!([{ "from": "Welding/Robot cell", "to": "Welding/Robots/Robot cell" }]);
    folder.library("libraries", robots_3);

    let mut file = line();
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Heavy pallet", "parent": "conveyors/Pallet" }));
    let mut model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    model.upgrade("robots", 3, &[], &folder.places()).expect("an upgrade to robots 3");
    assert_eq!(model.libraries, [("robots".to_string(), 3)]);
    assert_eq!(model.class("Cells/My cell").unwrap().parent, "robots/Welding/Robots/Robot cell");
    assert_eq!(model.class("Heavy pallet").unwrap().parent, "conveyors/Pallets/Pallet", "conveyors' moves too, as robots 3 builds on conveyors 4");
    assert_eq!(model.expectations[0].text, "every robots/Welding/Robots/Robot cell.working_share since start <= 100%");
    assert_eq!(model.check(), vec![], "linked again with the new versions");
    let saved = model.save();
    assert!(load_with_libraries(&saved, &folder.places()).is_ok(), "{saved}");

    let refused = |model: &mut Model, version: u32, library: &str| model.upgrade(library, version, &[], &folder.places()).unwrap_err().to_string();
    assert!(refused(&mut model, 3, "robots").contains("an upgrade goes to a later version"));
    assert!(refused(&mut model, 4, "robots").contains("library `robots` version 4 isn't installed"));
    assert!(refused(&mut model, 2, "paint").contains("doesn't use the library `paint`"));
}

#[test]
fn a_library_class_copied_into_the_model_brings_the_classes_it_derives_from_and_is_the_model_s_own() {
    let folder = installed("copy");
    let mut model = load_with_libraries(&line().to_string(), &folder.places()).unwrap();
    let copies = model.copy_into_model("robots/Welding/Fast cell").unwrap();
    assert_eq!(copies, ["Welding/Fast cell", "Welding/Robot cell"]);
    let fast = model.class("Welding/Fast cell").unwrap();
    assert_eq!((fast.parent.as_str(), fast.library.as_deref()), ("Welding/Robot cell", None));
    let cell = model.class("Welding/Robot cell").unwrap();
    assert_eq!(cell.parent, "Station");
    assert_eq!(cell.attributes.process_time_rules, Some(vec!["when class = robots/Welding/Fixture pallet then 50s".to_string()]), "a class it names but doesn't derive from stays the library's");
    assert_eq!(model.check(), vec![]);
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["classes"].as_array().unwrap().len(), 3, "the copies are saved as the model's own: {saved}");
    assert!(model.copy_into_model("robots/Welding/Fast cell").unwrap_err().contains("already has a class `Welding/Fast cell`"));
    assert!(model.copy_into_model("Cells/My cell").unwrap_err().contains("isn't a class of a library"));
}

#[test]
fn a_model_using_no_library_loads_as_before() {
    let folder = Folder::new("none");
    let mut file = line();
    file.as_object_mut().unwrap().remove("libraries");
    file["classes"] = json!([{ "name": "Cells/My cell", "parent": "Station" }]);
    file["instances"][0]["attributes"].as_object_mut().unwrap().remove("mu_class");
    file.as_object_mut().unwrap().remove("expectations");
    let text = file.to_string();
    assert_eq!(load_with_libraries(&text, &folder.places()).unwrap(), load(&text).unwrap());
}

// ---------- Versions meeting and kept versions (PR M4) ----------

/// The line using conveyors 4 itself, a heavy pallet of its own on it, beside robots 2 on
/// conveyors 3.
fn meeting_line() -> Value {
    let mut file = line();
    file["libraries"] = json!({ "conveyors": 4, "robots": 2 });
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Heavy pallet", "parent": "conveyors/Pallet" }));
    file
}

fn meeting_folder(name: &str) -> Folder {
    let folder = installed(name);
    folder.library("libraries", conveyors(4));
    folder
}

fn conveyors_meeting() -> VersionsMeeting {
    VersionsMeeting {
        library: "conveyors".into(),
        versions: vec![
            MeetingVersion { version: 3, used_by: vec![(Some("robots".into()), "robots".into())] },
            MeetingVersion { version: 4, used_by: vec![(None, "conveyors".into())] },
        ],
    }
}

#[test]
fn versions_of_a_library_meeting_unanswered_are_a_problem_with_the_choices_as_data() {
    let folder = meeting_folder("meeting");
    let (model, found) = load_with_libraries_what_can_be_read(&meeting_line().to_string(), &folder.places());
    assert_eq!(model.meetings, [conveyors_meeting()]);
    has_problem(&found, "/libraries/robots", "versions of library `conveyors` meet: the model uses version 4, library `robots` uses version 3");
    has_problem(&found, "/libraries/robots", "Keep both, `\"conveyors\": {\"version\": 4, \"kept\": [3]}`, a kept version's classes then named `conveyors@3/<path>`");
    has_problem(&found, "/libraries/robots", "or use one, such as `\"robots\": {\"version\": <its version>, \"uses\": {\"conveyors\": 4}}`");
}

#[test]
fn a_kept_version_is_a_separate_set_of_classes_named_with_its_version() {
    let folder = meeting_folder("kept");
    let mut file = meeting_line();
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [3] });
    let model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    assert!(model.meetings.is_empty());
    assert!(names(&model).contains(&"conveyors/Pallet") && names(&model).contains(&"conveyors@3/Pallet"), "{:?}", names(&model));
    assert_eq!(model.class("robots/Welding/Fixture pallet").unwrap().parent, "conveyors@3/Pallet", "robots builds on the kept version 3");
    assert_eq!(model.class("Heavy pallet").unwrap().parent, "conveyors/Pallet", "the model's own name is version 4");
    assert_eq!(model.class("conveyors@3/Pallet").unwrap().library.as_deref(), Some("conveyors@3"));
    assert_eq!(model.library_of("conveyors@3/Pallet").unwrap().library.version, 3);
    let robots = model.linked.iter().find(|linked| linked.name_in_model == "robots").unwrap();
    assert_eq!(robots.builds_on, [("conveyors".to_string(), "conveyors@3".to_string())]);
    // The model may name the kept version's classes itself.
    let mut own = file.clone();
    own["classes"].as_array_mut().unwrap().push(json!({ "name": "Old pallet", "parent": "conveyors@3/Pallet" }));
    assert!(load_with_libraries(&own.to_string(), &folder.places()).is_ok());
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["libraries"], json!({ "conveyors": { "version": 4, "kept": [3] }, "robots": 2 }));
    let events = run_for(&model.to_description(), SimTime::from_secs(3600));
    assert!(!events.is_empty(), "it runs");
}

/// A library of tables, and one building on it whose table class, instance attribute and cells name
/// its own MU class, the columns and types declared in the first.
fn tables_across_libraries(name: &str) -> Folder {
    let folder = Folder::new(name);
    for version in [1, 2] {
        folder.library("libraries", json!({
            "format_version": 1, "name": "base", "version": version,
            "classes": [
                { "name": "Times", "parent": "Table", "attributes": { "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }] } },
                { "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "takes": { "type": "Table", "columns": [{ "name": "Part", "type": "Class<MU>" }] } } } }
            ]
        }));
    }
    folder.library("libraries", json!({
        "format_version": 1, "name": "cells", "version": 1, "libraries": { "base": 1 },
        "classes": [
            { "name": "Frame", "parent": "MU" },
            { "name": "Cell times", "parent": "base/Times", "attributes": { "rows": [["Frame", "00:00:30"]] } },
            { "name": "Big press", "parent": "base/Press", "attributes": { "takes": [["Frame"]] } }
        ]
    }));
    folder
}

#[test]
fn a_librarys_tables_name_its_classes_though_another_library_gave_them_their_columns() {
    let folder = tables_across_libraries("tables");
    let mut file = json!({
        "format_version": 5, "libraries": { "cells": 1 },
        "instances": [{ "name": "Times", "class": "cells/Cell times" }, { "name": "Press", "class": "cells/Big press" }],
        "connections": []
    });
    let rows = |model: &Model, class: &str| crabsim_model::Class::clone(model.class(class).unwrap()).attributes;
    let model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    let text = format!("{:?} {:?}", rows(&model, "cells/Cell times").rows, rows(&model, "cells/Big press").own_values);
    assert_eq!(text.matches("cells/Frame").count(), 2, "{text}");
    // At a kept version, too, where the class it derives from has another name in the model.
    file["libraries"] = json!({ "base": { "version": 2, "kept": [1] }, "cells": 1 });
    let mut model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    assert_eq!(model.class("cells/Cell times").unwrap().parent, "base@1/Times");
    // A class copied into the model names the copy only where it is one.
    model.copy_into_model("cells/Frame").unwrap();
    model.copy_into_model("cells/Cell times").unwrap();
    let text = format!("{:?}", rows(&model, "Cell times").rows);
    assert!(text.contains("cells/Frame"), "{text}");
    assert_eq!(load_with_libraries(&model.save(), &folder.places()).unwrap(), model);
}

#[test]
fn a_library_and_what_it_brings_can_use_another_version_in_place_of_the_one_pinned() {
    let folder = meeting_folder("uses");
    let mut file = meeting_line();
    file["libraries"]["robots"] = json!({ "version": 2, "uses": { "conveyors": 4 } });
    let model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    assert_eq!(model.class("robots/Welding/Fixture pallet").unwrap().parent, "conveyors/Pallet");
    assert!(!names(&model).iter().any(|name| name.contains('@')), "only version 4 is linked: {:?}", names(&model));
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["libraries"]["robots"], json!({ "version": 2, "uses": { "conveyors": 4 } }));
}

#[test]
fn using_a_library_whose_versions_meet_is_refused_with_the_meetings_until_answered() {
    let folder = meeting_folder("use");
    let mut file = meeting_line();
    file["libraries"] = json!({ "conveyors": 4 });
    file["classes"] = json!([{ "name": "Heavy pallet", "parent": "conveyors/Pallet" }]);
    file["instances"] = json!([]);
    file["connections"] = json!([]);
    file["expectations"] = json!([]);
    let mut model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    let before = model.clone();
    assert_eq!(model.use_library("robots", 2, &[], &folder.places()), Err(LibraryRefused::Meetings(vec![conveyors_meeting()])));
    assert_eq!(model, before, "refused, the model unchanged");
    assert!(model.use_library("conveyors", 3, &[], &folder.places()).unwrap_err().to_string().contains("uses `conveyors` version 4 already"));

    let mut kept = model.clone();
    kept.use_library("robots", 2, &[MeetingAnswer { library: "conveyors".into(), choice: MeetingChoice::KeepAll }], &folder.places()).unwrap();
    assert_eq!(kept.version_choices.kept, [("conveyors".to_string(), vec![3])]);
    assert_eq!(kept.class("robots/Welding/Fixture pallet").unwrap().parent, "conveyors@3/Pallet");

    let mut one = model.clone();
    one.use_library("robots", 2, &[MeetingAnswer { library: "conveyors".into(), choice: MeetingChoice::Use(4) }], &folder.places()).unwrap();
    assert_eq!(one.version_choices.uses, [("robots".to_string(), vec![("conveyors".to_string(), 4)])]);
    assert_eq!(one.class("robots/Welding/Fixture pallet").unwrap().parent, "conveyors/Pallet");

    let wrong = model.clone().use_library("robots", 2, &[MeetingAnswer { library: "conveyors".into(), choice: MeetingChoice::Use(5) }], &folder.places());
    assert!(wrong.unwrap_err().to_string().contains("version 5 of `conveyors` doesn't meet here: choose one of 3, 4"));
}

#[test]
fn a_loaded_model_s_meeting_is_answered_in_its_libraries() {
    let folder = meeting_folder("answer");
    let (mut model, _) = load_with_libraries_what_can_be_read(&meeting_line().to_string(), &folder.places());
    model.answer_meetings(&[MeetingAnswer { library: "conveyors".into(), choice: MeetingChoice::Use(3) }], &folder.places()).unwrap();
    assert_eq!(model.libraries, [("conveyors".to_string(), 3), ("robots".to_string(), 2)], "the model's own entry uses version 3");
    assert!(model.meetings.is_empty());
    assert!(load_with_libraries(&model.save(), &folder.places()).is_ok());
}

#[test]
fn a_kept_version_s_code_module_is_called_by_its_own_name() {
    let folder = Folder::new("kept-code");
    let mut conveyors_3 = conveyors(3);
    conveyors_3["code"] = json!(["conveyors"]);
    conveyors_3["classes"].as_array_mut().unwrap().push(json!({ "name": "Belt", "parent": "Conveyor", "attributes": { "on_entry": { "code": { "function": "conveyors.count" } } } }));
    folder.library("libraries", conveyors_3);
    let mut conveyors_4 = conveyors(4);
    conveyors_4["code"] = json!(["conveyors"]);
    folder.library("libraries", conveyors_4);
    let mut robots = robots();
    robots["code"] = json!(["robots"]);
    robots["classes"][1]["attributes"]["on_exit"] = json!({ "code": { "function": "conveyors.route" } });
    folder.library("libraries", robots);
    let mut file = meeting_line();
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [3] });
    let model = load_with_libraries_what_can_be_read(&file.to_string(), &folder.places()).0;
    let call = |class: &str, hook: fn(&crabsim_model::Attributes) -> Option<&crabsim_model::CodeHook>| hook(&model.class(class).unwrap().attributes).unwrap().code.function.clone();
    assert_eq!(call("conveyors@3/Belt", |attributes| attributes.on_entry.as_ref()), "conveyors@3.count", "the kept version's own calls");
    assert_eq!(call("robots/Welding/Fast cell", |attributes| attributes.on_exit.as_ref()), "conveyors@3.route", "robots calls the version it builds on");
    assert!(crabsim_model::is_function_name("conveyors@3.route") && !crabsim_model::is_function_name("conveyors@.route") && !crabsim_model::is_function_name("conveyors@x.route"));
}

#[test]
fn mus_of_one_kept_version_reaching_a_line_naming_the_other_are_warned_of() {
    let folder = meeting_folder("warning");
    let mut file = meeting_line();
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [3] });
    // Version 4's pallets into a sorter timing version 3's, then into Weld 1 and Shipping.
    file["instances"] = json!([
        { "name": "Pallets", "class": "Source", "stream": 0, "attributes": { "interval": "60", "mu_class": "conveyors/Pallet" } },
        { "name": "Sorter", "class": "Station", "stream": 1, "attributes": { "process_time": { "rules": ["when class = conveyors@3/Pallet then 30s"], "default": "20" } } },
        { "name": "Weld 1", "class": "Cells/My cell", "stream": 2 },
        { "name": "Shipping", "class": "Drain", "stream": 3 }
    ]);
    file["connections"] = json!([
        { "from": "Pallets", "to": "Sorter", "exit": 1, "entrance": 1 },
        { "from": "Sorter", "to": "Weld 1", "exit": 1, "entrance": 1 },
        { "from": "Weld 1", "to": "Shipping", "exit": 1, "entrance": 1 }
    ]);
    file["expectations"] = json!([{ "id": "old", "text": "Shipping.entering_mu.class = conveyors@3/Pallet" }, { "id": "both", "text": "Shipping.entering_mu.class = conveyors/Pallet" }]);
    let model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    let warnings = model.warnings();
    has_problem(&warnings, "/instances/1", "MUs of `conveyors/Pallet`, built on `conveyors` version 4, come here from `Pallets`, but it names `conveyors@3/Pallet` of version 3 and no class of version 4");
    has_problem(&warnings, "/expectations/0", "it names `conveyors@3/Pallet` of `conveyors` version 3 and no class of version 4, but `Pallets` makes MUs of `conveyors/Pallet`");
    assert!(!warnings.iter().any(|warning| warning.pointer == "/expectations/1" || warning.pointer == "/instances/3"), "{warnings:#?}");

    // Naming version 4's pallet too answers it.
    file["instances"][1]["attributes"]["process_time"]["rules"] = json!(["when class = conveyors@3/Pallet then 30s", "when class = conveyors/Pallet then 25s"]);
    let model = load_with_libraries(&file.to_string(), &folder.places()).unwrap();
    assert!(!model.warnings().iter().any(|warning| warning.pointer == "/instances/1"));
}

#[test]
fn choices_that_don_t_read_are_problems_at_their_place() {
    let folder = meeting_folder("choices");
    let mut file = meeting_line();
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [4] });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors/kept", "version 4 is the one the model uses, so it can't be kept beside itself");
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [3, 3] });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors/kept", "`kept` lists a version twice");
    file["libraries"]["conveyors"] = json!({ "version": 4, "uses": { "paint": 1 } });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors/uses/paint", "`conveyors` brings no library `paint`");
    file["libraries"]["conveyors"] = json!({ "kept": [3] });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors", "`version` is missing");
    file["libraries"]["conveyors"] = json!({ "version": 4, "keep": [3] });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors/keep", "");
    file["libraries"]["conveyors"] = json!({ "version": 4, "kept": [5] });
    has_problem(&problems(&file, &folder.places()), "/libraries/conveyors/kept", "library `conveyors` version 5 isn't installed");
}
