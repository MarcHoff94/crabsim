//! Models using libraries (ADR 0040, spec issue 339, PR M3): each pinned version and the ones it
//! builds on found in the models folder's `libraries/` or an installed root, their classes linked
//! under the library's name and never saved, a cycle and a missing version refused at the model's
//! `libraries` entry, a library class's problems pointing there, upgrading by recorded moves,
//! copying a class into the model, and phase 4's code libraries read in.

use crabsim::{ModelDescription, Recording, SimTime, SimulationRun};
use crabsim_model::{load, load_with_libraries, LibraryPlaces, Model, Problem};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A models folder of its own, removed afterwards.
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

/// The robots and conveyors 3 in the models folder's copies.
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
    // The models folder's copy comes first.
    let mut changed = robots();
    changed["classes"][0]["attributes"]["process_time"]["default"] = json!("20");
    folder.library("libraries", changed);
    let model = load_with_libraries(&line().to_string(), &places).unwrap();
    assert_eq!(model.class("robots/Welding/Robot cell").unwrap().attributes.process_time, Some(SimTime::from_secs(20)));
    assert_eq!(model.library_of("robots/Welding/Robot cell").unwrap().folder, LibraryPlaces::version_folder(&folder.0.join("libraries"), "robots", 2));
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
fn two_versions_of_one_library_meeting_are_a_problem_until_kept_versions_come() {
    let folder = installed("meeting");
    folder.library("libraries", conveyors(4));
    let mut file = line();
    file["libraries"] = json!({ "conveyors": 4, "robots": 2 });
    has_problem(&problems(&file, &folder.places()), "/libraries/robots", "two versions of library `conveyors` meet: the model uses version 4 and library `robots` uses version 3");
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
    assert_eq!(sorting.wasm(), folder.0.join("code/lib/sorting/v2.wasm"));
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
    model.upgrade("robots", 3, &folder.places()).expect("an upgrade to robots 3");
    assert_eq!(model.libraries, [("robots".to_string(), 3)]);
    assert_eq!(model.class("Cells/My cell").unwrap().parent, "robots/Welding/Robots/Robot cell");
    assert_eq!(model.class("Heavy pallet").unwrap().parent, "conveyors/Pallets/Pallet", "conveyors' moves too, as robots 3 builds on conveyors 4");
    assert_eq!(model.expectations[0].text, "every robots/Welding/Robots/Robot cell.working_share since start <= 100%");
    assert_eq!(model.check(), vec![], "linked again with the new versions");
    let saved = model.save();
    assert!(load_with_libraries(&saved, &folder.places()).is_ok(), "{saved}");

    assert!(model.upgrade("robots", 3, &folder.places()).unwrap_err().contains("an upgrade goes to a later version"));
    assert!(model.upgrade("robots", 4, &folder.places()).unwrap_err().contains("library `robots` version 4 isn't installed"));
    assert!(model.upgrade("paint", 2, &folder.places()).unwrap_err().contains("doesn't use the library `paint`"));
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
