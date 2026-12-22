//! Models using libraries through the catalogue (ADR 0040, spec issue 339, PR A1): installed
//! versions in crabsim's home, a version a model comes to use copied into the models folder's
//! `libraries/`, using and upgrading only by a request the user accepts, which counts as a change,
//! library classes read-only in the model, `get_library`, the store recording each run's versions
//! (tables version 14), and removing an installed version while the models folder keeps its copy.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

/// A models folder and crabsim's own folder beside it, with catalogues on them.
struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        place.install(conveyors(1));
        place.install(conveyors(2));
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }

    /// Installs a library version in crabsim's home, as publishing or importing will.
    fn install(&self, file: Value) {
        let (name, version) = (file["name"].as_str().unwrap().to_string(), file["version"].as_u64().unwrap());
        self.home.write(&format!("libraries/{name}/v{version}/library.json"), &file.to_string());
    }
}

/// Conveyors 1 has a Belt station and a Pallet; version 2 moved the Belt into `Lines/`.
fn conveyors(version: u32) -> Value {
    let belt = if version == 1 { "Belt" } else { "Lines/Belt" };
    let mut file = json!({
        "format_version": 1, "name": "conveyors", "version": version, "description": "Belts and pallets",
        "classes": [
            { "name": belt, "parent": "Station", "attributes": { "process_time": "00:00:04" } },
            { "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }
        ]
    });
    if version == 2 {
        file["moves"] = json!([{ "from": "Belt", "to": "Lines/Belt" }]);
    }
    file
}

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    common::assert_fits_unless_edited(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    common::call(catalogue, name, input).expect_err("should be refused").to_json()
}

fn message(refusal: &Value) -> &str {
    refusal["message"].as_str().unwrap()
}

#[test]
fn a_model_uses_a_library_only_by_a_request_the_user_accepts() {
    let place = Place::new("use");
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "use belts", "doing": "asking for conveyors" }));

    // Nothing used yet: get_library says what the model uses, and crabsim's built-ins are there.
    let none = refused(&agent, "get_library", json!({ "path": "line.json", "library": "conveyors" }));
    assert!(message(&none).contains("it uses none") && message(&none).contains("use_library"), "{none}");
    let built_in = ok(&agent, "get_library", json!({ "path": "line.json", "library": "crabsim" }));
    assert!(built_in["classes"].as_array().unwrap().iter().any(|class| class["name"] == "Station"), "{built_in}");

    // An agent can't write `libraries` itself.
    let text = place.folder.read("line.json");
    let using = text.replacen("{", "{\"libraries\": {\"conveyors\": 1},", 1);
    let written = refused(&agent, "write_model", json!({ "path": "line.json", "text": using, "overwrite": true }));
    assert_eq!(written["kind"], "agreed", "{written}");
    assert!(message(&written).contains("changes the libraries the model uses"), "{written}");

    // It proposes it; a version not installed, or a name that isn't a library's, is refused.
    let missing = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "use_library": { "library": "conveyors", "version": 7 } }] }));
    assert!(message(&missing).contains("installed versions are 1 and 2"), "{missing}");
    let crabsim = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "use_library": { "library": "crabsim" } }] }));
    assert!(message(&crabsim).contains("built-in classes"), "{crabsim}");
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "the line's belts are standard", "use_library": { "library": "conveyors", "version": 1 } }] }));
    let status = ok(&agent, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][0]["use_library"], json!({ "library": "conveyors", "version": 1 }), "{status}");

    // The user accepts: the version is copied into the models folder and the model uses it, which
    // is a change the agent reads before its next one.
    let user = place.open(Source::Cli);
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["library_used"], json!({ "library": "conveyors", "version": 1 }), "{answered}");
    assert!(place.folder.join("libraries/conveyors/v1/library.json").is_file());
    assert!(!place.folder.join("libraries/conveyors/v2").exists(), "only the version used is copied");
    let saved: Value = serde_json::from_str(&place.folder.read("line.json")).unwrap();
    assert_eq!(saved["libraries"], json!({ "conveyors": 1 }));
    assert!(saved.get("classes").is_none(), "a library's classes are never saved in the model: {saved}");
    let stale = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "set_model_description", "description": "x" }] }));
    assert_eq!(stale["kind"], "model_changed", "{stale}");
    ok(&agent, "read_model", json!({ "path": "line.json" }));

    // Nor which versions it keeps where two meet, the user's choice too.
    let keeping = place.folder.read("line.json").replacen("\"conveyors\": 1", "\"conveyors\": {\"version\": 1, \"kept\": [2]}", 1);
    let kept = refused(&agent, "write_model", json!({ "path": "line.json", "text": keeping, "overwrite": true }));
    assert_eq!(kept["kind"], "agreed", "{kept}");
    assert!(message(&kept).contains("keeps or uses where two meet"), "{kept}");

    // The library as the model sees it, and one class's attributes as its file writes them.
    let library = ok(&agent, "get_library", json!({ "path": "line.json", "library": "conveyors" }));
    assert_eq!(library["version"], "1");
    assert_eq!(library["description"], "Belts and pallets");
    assert_eq!(library["classes"], json!([{ "name": "conveyors/Belt", "parent": "Station" }, { "name": "conveyors/Pallet", "parent": "MU" }]), "{library}");
    let belt = ok(&agent, "get_library", json!({ "path": "line.json", "library": "conveyors", "class": "conveyors/Belt" }));
    assert_eq!(belt["class"]["attributes"]["process_time"], "00:00:04", "{belt}");

    // Its classes are the model's to use and derive from, never to change.
    let changed = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "class": "conveyors/Belt" }, "attribute": "capacity", "value": 2 }] }));
    assert!(message(&changed).contains("a class of library `conveyors` version 1"), "{changed}");
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "set_class", "name": "Work", "class": "conveyors/Belt" }] }));

    // A run records the version it used.
    ok(&agent, "start_run", json!({ "model": "line.json", "length": "1h" }));
    agent.wait_for_runs();
    let used = ok(&agent, "query_results", json!({ "sql": "SELECT library, version, needed_by FROM run_libraries" }));
    assert_eq!(used["rows"], json!([["conveyors", 1, null]]), "{used}");

    // Upgrading is a request too, only to a later version; accepting it rewrites the model by the
    // moves the versions recorded.
    let older = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "use_library": { "library": "conveyors", "version": 1 } }] }));
    assert!(message(&older).contains("uses `conveyors` version 1 already"), "{older}");
    let both = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "module": "routing" }, "use_library": { "library": "conveyors" } }] }));
    assert!(message(&both).contains("only one of them"), "{both}");
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "newest belts", "use_library": { "library": "conveyors" } }] }));
    assert_eq!(ok(&agent, "get_status", json!({ "path": "line.json", "full": true }))["requests"][1]["use_library"]["version"], 2);
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
    let saved: Value = serde_json::from_str(&place.folder.read("line.json")).unwrap();
    assert_eq!(saved["libraries"], json!({ "conveyors": 2 }));
    let work = saved["instances"].as_array().unwrap().iter().find(|instance| instance["name"] == "Work").unwrap();
    assert_eq!(work["class"], "conveyors/Lines/Belt", "{saved}");

    // Removing an installed version is always allowed; the models folder keeps the copy a stored
    // run used.
    let removed = ok(&user, "remove_library", json!({ "library": "conveyors", "version": 1 }));
    assert_eq!(removed["uninstalled"], true, "{removed}");
    assert_eq!(removed["removed_from_folder"], false, "{removed}");
    assert!(!place.home.join("libraries/conveyors/v1").exists());
    assert!(place.folder.join("libraries/conveyors/v1/library.json").is_file());
    // The run reads back from the kept copy.
    ok(&agent, "run_results", json!({ "run": "run-1" }));
    ok(&agent, "describe_model", json!({ "run": "run-1" }));
}

#[test]
fn the_models_folder_keeps_library_versions_apart_from_its_models() {
    let place = Place::new("apart");
    // A version copied into the models folder, sources and all, doesn't make it source code, and
    // its library.json is no model file.
    place.folder.write("libraries/conveyors/v1/library.json", &conveyors(1).to_string());
    place.folder.write("libraries/conveyors/v1/conveyors/src/lib.rs", "// a library's sources\n");
    let user = place.open(Source::Cli);
    let models = ok(&user, "list_models", json!({}));
    assert_eq!(models["models"], json!(["line.json"]), "{models}");
    let into = refused(&user, "write_model", json!({ "path": "libraries/conveyors/v1/library.json", "text": LINE, "overwrite": true }));
    assert!(message(&into).contains("holds the library versions"), "{into}");
}

#[test]
fn a_library_found_only_in_crabsims_home_is_copied_into_the_models_folder_when_a_model_runs() {
    let place = Place::new("run-copies");
    let user = place.open(Source::Cli);
    let text = place.folder.read("line.json").replacen("{", "{\"libraries\": {\"conveyors\": 2},", 1);
    ok(&user, "write_model", json!({ "path": "line.json", "text": text, "overwrite": true }));
    assert!(!place.folder.join("libraries").exists());
    ok(&user, "start_run", json!({ "model": "line.json", "length": "10min" }));
    user.wait_for_runs();
    assert!(place.folder.join("libraries/conveyors/v2/library.json").is_file());
}

#[test]
fn deleting_a_version_a_model_has_only_in_crabsims_home_leaves_the_models_folder_a_copy() {
    let place = Place::new("remove-copies");
    let user = place.open(Source::Cli);
    let text = place.folder.read("line.json").replacen("{", "{\"libraries\": {\"conveyors\": 2},", 1);
    ok(&user, "write_model", json!({ "path": "line.json", "text": text, "overwrite": true }));
    let removed = ok(&user, "remove_library", json!({ "library": "conveyors", "version": 2 }));
    assert_eq!((&removed["uninstalled"], &removed["removed_from_folder"]), (&json!(true), &json!(false)), "{removed}");
    assert!(place.folder.join("libraries/conveyors/v2/library.json").is_file());
    let status = ok(&user, "validate_model", json!({ "path": "line.json" }));
    assert_eq!(status["valid"], true, "{status}");
}
