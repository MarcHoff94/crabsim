//! Reading in phase 4's code as libraries (ADR 0040, spec issue 339, PR A2c), when a crabsim file is
//! made of a folder an older crabsim worked on: `code/lib/<name>/v<N>/` becomes library `<name>`'s
//! version N and each module shared in `code/` library `<module>`'s version 1, the models calling a
//! shared module name its library, a change of crabsim's own. The folder stays as it was, and so does
//! the code of one made since.

mod common;

use common::{TempFolder, TempProject};
use crabsim_catalogue::{make_file_from_folder, Catalogue, FromFolder, Settings, Source};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Place {
    /// The folder the older crabsim worked on.
    folder: TempFolder,
    home: TempFolder,
    file: PathBuf,
}

impl Place {
    /// A folder made before libraries: `every-nth.json` calls the shared module `routing`, and
    /// `sorting.json` names `code/lib/`'s `sorting` version 1.
    fn older(name: &str) -> Place {
        let folder = TempFolder::new(name);
        let place = Place { file: folder.join("new.crabsim"), folder, home: TempFolder::new(&format!("{name}-home")) };
        place.add_module("code/routing", "code/routing.wasm");
        place.add_module("code/lib/sorting/v1", "code/lib/sorting/v1.wasm");
        let every_nth = std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap();
        place.folder.write("every-nth.json", &every_nth);
        let sorting = every_nth.replace("routing.", "sorting.").replacen("{", "{\"libraries\": {\"sorting\": 1},", 1);
        place.folder.write("sorting.json", &sorting);
        std::fs::create_dir(place.folder.join(".crabsim")).unwrap();
        place
    }

    fn make_file(&self) -> FromFolder {
        make_file_from_folder(&self.folder.path, None, &self.file, &self.home.path).unwrap()
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.file, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }

    fn add_module(&self, sources: &str, wasm: &str) {
        std::fs::create_dir_all(self.folder.join(&format!("{sources}/src"))).unwrap();
        std::fs::copy(repository().join("code-examples/routing/src/lib.rs"), self.folder.join(&format!("{sources}/src/lib.rs"))).unwrap();
        std::fs::copy(repository().join("code-examples/routing/Cargo.toml"), self.folder.join(&format!("{sources}/Cargo.toml"))).unwrap();
        std::fs::copy(crabsim_code::testing::routing(), self.folder.join(wasm)).unwrap();
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"))
}

fn model(user: &Catalogue, path: &str) -> Value {
    serde_json::from_str(&user.project().tree().read_text(path).unwrap()).unwrap()
}

/// A version read in holds only its code module, named like the library, in the crabsim file and
/// crabsim's home.
fn assert_read_in(place: &Place, user: &Catalogue, name: &str, version: u32) {
    for root in [user.project().tree().clone(), crabsim_model::TreeFolder::from(place.home.path.clone())] {
        let folder = root.folder(&format!("libraries/{name}/v{version}"));
        let library: Value = serde_json::from_str(&folder.read_text("library.json").unwrap()).unwrap();
        assert_eq!((&library["name"], &library["version"], &library["code"]), (&json!(name), &json!(version), &json!([name])), "{library}");
        assert!(folder.has_file(&format!("{name}.wasm")), "{}", folder.place().display());
        assert!(folder.has_file(&format!("{name}/src/lib.rs")));
        assert!(folder.read_text(&format!("{name}/Cargo.toml")).unwrap().contains(&format!("name = \"{name}\"")));
    }
}

#[test]
fn an_older_folder_s_code_is_read_in_as_libraries_and_its_models_run_as_before() {
    let place = Place::older("read-in");
    let made = place.make_file();
    assert_eq!(made.notes, ["The code its models shared is in libraries now: `sorting` version 1, `routing` version 1."]);
    let user = place.open(Source::Cli);

    assert_read_in(&place, &user, "sorting", 1);
    assert_read_in(&place, &user, "routing", 1);
    // The model calling the shared module names its library; the one naming `code/lib/`'s
    // version needs no change.
    assert_eq!(model(&user, "every-nth.json")["libraries"], json!({ "routing": 1 }));
    assert_eq!(model(&user, "sorting.json")["libraries"], json!({ "sorting": 1 }));
    let history = ok(&user, "get_history", json!({ "path": "every-nth.json" }));
    assert_eq!(history["entries"][0]["author"], "crabsim", "{history:#}");
    assert!(history["entries"][0]["what"].as_str().unwrap().contains("`routing` as a library"), "{history:#}");
    // It is out of the file's `code/`, and the folder stays as it was.
    assert!(!user.project().tree().has_folder("code"));
    assert!(["code/lib/sorting/v1.wasm", "code/routing/src/lib.rs", "code/routing.wasm"].iter().all(|kept| place.folder.join(kept).is_file()));
    assert!(!place.folder.join("libraries").exists());

    // Both models are valid and run, and an agent changes the one crabsim changed.
    let mut runs = Vec::new();
    for path in ["every-nth.json", "sorting.json"] {
        let valid = ok(&user, "validate_model", json!({ "path": path }));
        assert_eq!(valid["valid"], true, "{path}: {valid}");
        runs.push(ok(&user, "start_run", json!({ "model": path, "length": "1h" }))["run"].clone());
    }
    user.wait_for_runs();
    for run in runs {
        let status = ok(&user, "run_status", json!({ "run": run }));
        assert_eq!((&status["state"], &status["failed"]), (&json!("done"), &json!(0)), "{status}");
    }
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "every-nth.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "every-nth.json", "changes": [{ "change": "set_model_description", "description": "routed" }] }));
    ok(&agent, "release_model", json!({ "path": "every-nth.json" }));
}

#[test]
fn a_shared_module_a_model_with_problems_calls_stays_in_code() {
    let place = Place::older("read-in-problems");
    let mut broken: Value = serde_json::from_str(&place.folder.read("every-nth.json")).unwrap();
    broken["connections"][0]["to"] = json!("Nowhere");
    place.folder.write("broken.json", &broken.to_string());
    let made = place.make_file();
    assert!(made.notes.iter().any(|note| note.contains("Still shared in `code/`") && note.contains("`routing`")), "{:?}", made.notes);
    let user = place.open(Source::Cli);

    // The library is there, and the valid model names it; the other is left as it is, so the module
    // stays where it reads it.
    assert_read_in(&place, &user, "routing", 1);
    assert_eq!(model(&user, "every-nth.json")["libraries"], json!({ "routing": 1 }));
    assert!(model(&user, "broken.json").get("libraries").is_none());
    assert!(user.project().tree().has_file("code/routing.wasm") && user.project().tree().has_file("code/routing/src/lib.rs"));
}

#[test]
fn a_folder_made_since_libraries_keeps_its_shared_code() {
    let place = Place::older("read-in-new");
    place.folder.write(".crabsim/libraries-read-in", "");
    assert_eq!(place.make_file().notes, Vec::<String>::new());
    let user = place.open(Source::Cli);
    assert!(user.project().tree().has_file("code/routing.wasm") && !user.project().tree().has_folder("libraries"));
}

#[test]
fn a_crabsim_files_own_shared_code_is_never_read_in() {
    let project = TempProject::new("read-in-never");
    project.write_bytes("code/routing.wasm", &std::fs::read(crabsim_code::testing::routing()).unwrap());
    drop(project.open(Source::Cli));
    assert_eq!(project.all_in(""), ["code/routing.wasm"]);
}
