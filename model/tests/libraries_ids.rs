//! What a library is told from another of its name by (ADR 0049): its id, worked out alike on every
//! computer for a library from before ids; another library installed under the name is never taken for
//! the project's; and a model uses a library made from another in that one's place.

use crabsim_model::{is_library_id, libraries_named, library_id, load_with_libraries, load_with_libraries_what_can_be_read, version_hash, versions_in, LibraryPlaces, TreeFolder};
use serde_json::{json, Value};
use std::path::PathBuf;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let folder = std::env::temp_dir().join(format!("crabsim-library-ids-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Temp(folder)
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn library(&self, version: u32, seconds: u32, id: Option<&str>) {
        let mut library = json!({ "format_version": 1, "name": "belts", "version": version,
            "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": format!("00:00:{seconds:02}") } }] });
        if let Some(id) = id {
            library["id"] = json!(id);
        }
        self.write(&format!("libraries/belts/v{version}/library.json"), &library.to_string());
    }

    fn versions(&self) -> TreeFolder {
        self.0.join("libraries/belts").into()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ID: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn a_library_from_before_ids_gets_one_from_its_version_1_and_never_another() {
    let home = Temp::new("old");
    home.write("libraries/belts/v1/library.json", r#"{"format_version":1,"name":"belts","version":1,"code":["belts"]}"#);
    home.write("libraries/belts/v1/belts/src/lib.rs", "// code\n");
    let first = library_id(&home.versions(), "belts").unwrap();
    // Written down: every crabsim there will ever be works out this very id, or two computers take
    // one library for two.
    assert_eq!(first, "55da417e767b9b2941243053ee92d940");
    // However and wherever it was built, and with the line ends Git gives it on Windows.
    for (file, text) in [("belts.wasm", "built"), ("belts/Cargo.toml", "[package]"), ("belts/Cargo.lock", "locked"), ("belts/target/debug/junk", "built"), ("belts/src/lib.rs", "// code\r\n"), (".DS_Store", "x"), ("belts/src/.lib.rs.swp", "x"), ("belts/src/lib.rs~", "x"), ("desktop.ini", "x"), ("Thumbs.db", "x")] {
        home.write(&format!("libraries/belts/v1/{file}"), text);
        assert_eq!(library_id(&home.versions(), "belts").as_ref(), Some(&first), "{file}");
    }
    home.library(2, 5, None);
    assert_eq!(library_id(&home.versions(), "belts"), Some(first));
    assert_eq!(versions_in(&home.versions()), [1, 2]);
    // One stating an id has that one, and without version 1 and an id nobody knows.
    home.library(3, 5, Some(ID));
    assert_eq!(library_id(&home.versions(), "belts").as_deref(), Some(ID));
    let part = Temp::new("part");
    part.library(2, 5, None);
    assert_eq!(library_id(&part.versions(), "belts"), None);
}

#[test]
fn another_library_installed_under_the_name_is_never_taken_for_the_projects() {
    let (project, home) = (Temp::new("project"), Temp::new("home"));
    project.library(1, 4, None);
    home.library(1, 9, None);
    home.library(2, 9, None);
    let places = LibraryPlaces::new(project.0.as_path()).and_installed(home.0.join("libraries"));
    assert!(places.another_installed("belts").is_some());
    assert!(places.installed_as("belts").is_empty());
    assert!(places.find("belts", 2).is_none());
    let problems = load_with_libraries(&LINE.replace("\"belts\":1", "\"belts\":2"), &places).unwrap_err();
    assert!(problems.iter().any(|problem| problem.message.contains("Another library called `belts`")), "{problems:?}");
    // The same one is found, and so is one nobody can tell from it.
    home.library(1, 4, None);
    assert!(places.find("belts", 2).is_some());
    home.library(1, 9, None);
    std::fs::remove_dir_all(project.0.join("libraries/belts/v1")).unwrap();
    project.library(3, 4, None);
    assert!(places.find("belts", 2).is_some());
}

const LINE: &str = r#"{"format_version":3,"libraries":{"belts":1},"classes":[{"name":"Slow belt","parent":"belts/Belt"}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"belts/Belt","position":{"x":3,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

#[test]
fn a_model_uses_a_library_made_from_another_in_its_place() {
    let project = Temp::new("in-place");
    project.library(1, 4, None);
    let places = LibraryPlaces::new(project.0.as_path());
    let mut model = load_with_libraries(LINE, &places).unwrap();
    let before = model.clone();
    // Not there yet: refused, the model as it was.
    assert!(model.use_in_place_of("belts", "own_belts", 1, &places).is_err());
    assert_eq!(model, before);
    let own = std::fs::read_to_string(project.0.join("libraries/belts/v1/library.json")).unwrap().replace("\"belts\"", "\"own_belts\"");
    project.write("libraries/own_belts/v1/library.json", &own);
    model.use_in_place_of("belts", "own_belts", 1, &places).unwrap();
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["libraries"], json!({ "own_belts": 1 }));
    assert_eq!((&saved["classes"][0]["parent"], &saved["instances"][1]["class"]), (&json!("own_belts/Belt"), &json!("own_belts/Belt")));
    assert!(!load_with_libraries_what_can_be_read(&model.save(), &places).0.linked.is_empty());
    assert!(model.use_in_place_of("belts", "own_belts", 1, &places).is_err(), "it uses `belts` no more");
}

#[test]
fn the_libraries_a_file_names_are_read_alone() {
    assert_eq!(libraries_named(LINE), [("belts".to_string(), 1)]);
    let kept = r#"{"format_version":4,"libraries":{"belts":{"version":4,"kept":[3]},"odd":"x"}}"#;
    assert_eq!(libraries_named(kept), [("belts".to_string(), 4)]);
    assert!(libraries_named("{").is_empty() && libraries_named(r#"{"libraries":[]}"#).is_empty());
    assert!(is_library_id(ID) && !is_library_id(&ID.to_uppercase()));
    let folder = Temp::new("hash");
    folder.library(1, 4, None);
    assert_eq!(version_hash(&folder.versions().folder("v1"), "belts").unwrap().len(), 64);
}

/// A library of belts with an MU class, an enum and code, and boxes that builds on it.
fn belts_and_boxes(folder: &Temp) {
    let belts = json!({ "format_version": 2, "name": "belts", "version": 1, "code": ["belts"], "enums": { "Colour": ["red", "blue"] }, "classes": [
        { "name": "Belt", "parent": "Station", "attributes": { "process_time": "00:00:04" } }, { "name": "Kinds/Box", "parent": "MU" }] });
    folder.write("libraries/belts/v1/library.json", &belts.to_string());
    folder.write("libraries/own_belts/v1/library.json", &belts.to_string().replace("\"belts\"", "\"own_belts\""));
    folder.write("libraries/boxes/v1/library.json", &json!({ "format_version": 2, "name": "boxes", "version": 1, "libraries": { "belts": 1 },
        "classes": [{ "name": "Big box", "parent": "belts/Kinds/Box" }] }).to_string());
}

/// A model naming the library `belts` wherever a model can.
fn naming_belts_everywhere() -> Value {
    let line = |id: &str| json!({ "id": id, "text": "every belts/Belt.entering_mu.class = belts/Kinds/Box", "scenarios": ["Slow"] });
    json!({
        "format_version": 5, "libraries": { "belts": 1 },
        "hooks": { "after_init": { "code": { "function": "belts.prepare" } }, "before_reset": { "code": { "function": "belts.tidy" } } },
        "classes": [{ "name": "Slow belt", "parent": "belts/Belt", "attributes": { "own_attributes": { "colour": { "type": "belts/Colour" } } } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "10", "mu_class": "belts/Kinds/Box" } },
            { "name": "Spare", "class": "belts/Belt", "position": { "x": 3, "y": 3 } },
            { "name": "Work", "class": "Slow belt", "position": { "x": 3, "y": 0 }, "attributes": {
                "on_entry": { "code": { "function": "belts.count" } },
                "colour": "blue",
                "distribution": { "rules": ["when class = belts/Kinds/Box then to Out", "otherwise to Out"] } } },
            { "name": "Out", "class": "Drain", "position": { "x": 6, "y": 0 } }],
        "connections": [{ "from": "In", "to": "Work", "exit": 1, "entrance": 1 }, { "from": "Work", "to": "Out", "exit": 1, "entrance": 1 }],
        "expectations": [line("e1")],
        "scenarios": [{ "name": "Slow", "length": "1h", "changes": [{ "classes": ["belts/Belt"], "attribute": "process_time", "value": "8" }] }],
        "requests": [{ "id": "r1", "reason": "faster", "agent": "claude-code", "drafts": [line("r1.1")] }]
    })
}

#[test]
fn no_name_of_the_library_it_was_made_from_is_left_in_a_model() {
    let folder = Temp::new("everywhere");
    belts_and_boxes(&folder);
    let places = LibraryPlaces::new(folder.0.as_path());
    let file = naming_belts_everywhere();
    let mut model = load_with_libraries(&file.to_string(), &places).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let as_own = model.save().replace("belts", "own_belts");
    model.use_in_place_of("belts", "own_belts", 1, &places).unwrap();
    assert_eq!(model.save(), as_own);
    assert!(model.builders_on("belts").is_empty());
}

#[test]
fn a_library_that_builds_on_the_one_replaced_still_brings_it_and_kept_versions_are_refused() {
    let folder = Temp::new("brought");
    belts_and_boxes(&folder);
    let places = LibraryPlaces::new(folder.0.as_path());
    let mut file: Value = serde_json::from_str(LINE).unwrap();
    file["libraries"] = json!({ "belts": 1, "boxes": 1 });
    let mut model = load_with_libraries(&file.to_string(), &places).unwrap();
    model.use_in_place_of("belts", "own_belts", 1, &places).unwrap();
    assert_eq!(model.builders_on("belts"), ["boxes"]);
    assert!(model.classes.iter().any(|class| class.name == "belts/Kinds/Box"));

    let second = std::fs::read_to_string(folder.0.join("libraries/belts/v1/library.json")).unwrap().replace("\"version\":1", "\"version\":2");
    folder.write("libraries/belts/v2/library.json", &second);
    file["libraries"] = json!({ "belts": { "version": 2, "kept": [1] }, "boxes": 1 });
    let mut model = load_with_libraries(&file.to_string(), &places).unwrap();
    let before = model.clone();
    let refused = format!("{:?}", model.use_in_place_of("belts", "own_belts", 1, &places).unwrap_err());
    assert!(refused.contains("keeps other versions"), "{refused}");
    assert_eq!(model, before);
}

/// A folder in which one file can't be read just now, as while another program holds it.
#[derive(Debug)]
struct Held(TreeFolder);

impl crabsim_model::FileTree for Held {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        if path.ends_with("lib.rs") { Err(std::io::ErrorKind::PermissionDenied.into()) } else { self.0.read(path) }
    }
    fn has_file(&self, path: &str) -> bool {
        self.0.has_file(path)
    }
    fn has_folder(&self, path: &str) -> bool {
        self.0.has_folder(path)
    }
    fn files(&self, folder: &str) -> Vec<String> {
        self.0.folder(folder).files()
    }
    fn folders(&self, folder: &str) -> Vec<String> {
        self.0.folder(folder).folders()
    }
    fn stamp(&self, path: &str) -> Option<crabsim_model::Stamp> {
        self.0.stamp(path)
    }
    fn place(&self, path: &str) -> PathBuf {
        self.0.place_of(path)
    }
}

#[test]
fn a_version_that_cant_be_read_whole_has_no_id_rather_than_another_one() {
    let home = Temp::new("held");
    home.library(1, 4, None);
    home.write("libraries/belts/v1/belts/src/lib.rs", "// code\n");
    assert!(library_id(&home.versions(), "belts").is_some());
    assert_eq!(library_id(&TreeFolder::new(std::sync::Arc::new(Held(home.versions()))), "belts"), None);
}
