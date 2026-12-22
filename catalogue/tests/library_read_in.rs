//! Reading in phase 4's code as libraries (ADR 0040, spec issue 339, PR A2c): on the first open
//! of a models folder made before libraries, `code/lib/<name>/v<N>/` becomes library `<name>`'s
//! version N and each module shared in `code/` library `<module>`'s version 1, the models calling
//! a shared module name its library, a change of crabsim's own, and what was read in is kept in
//! `.crabsim/read-in/`; a folder made since is only marked.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    /// A models folder made before libraries: `every-nth.json` calls the shared module `routing`,
    /// and `sorting.json` names `code/lib/`'s `sorting` version 1, both saved by crabsim.
    fn older(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        let user = place.open(Source::Cli);
        place.add_module("code/routing", "code/routing.wasm");
        place.add_module("code/lib/sorting/v1", "code/lib/sorting/v1.wasm");
        let every_nth = std::fs::read_to_string(repository().join("code-examples/routing/every-nth.json")).unwrap();
        user.call("write_model", json!({ "path": "every-nth.json", "text": every_nth })).unwrap();
        let sorting = every_nth.replace("routing.", "sorting.").replacen("{", "{\"libraries\": {\"sorting\": 1},", 1);
        user.call("write_model", json!({ "path": "sorting.json", "text": sorting })).unwrap();
        drop(user);
        // As crabsim before libraries left it: never read in.
        std::fs::remove_file(place.folder.join(".crabsim/libraries-read-in")).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }

    fn add_module(&self, sources: &str, wasm: &str) {
        std::fs::create_dir_all(self.folder.join(&format!("{sources}/src"))).unwrap();
        std::fs::copy(repository().join("code-examples/routing/src/lib.rs"), self.folder.join(&format!("{sources}/src/lib.rs"))).unwrap();
        std::fs::copy(repository().join("code-examples/routing/Cargo.toml"), self.folder.join(&format!("{sources}/Cargo.toml"))).unwrap();
        std::fs::copy(crabsim_code::testing::routing(), self.folder.join(wasm)).unwrap();
    }

    fn model(&self, path: &str) -> Value {
        serde_json::from_str(&self.folder.read(path)).unwrap()
    }

    /// What was kept as it was read in.
    fn kept(&self) -> PathBuf {
        let times: Vec<PathBuf> = std::fs::read_dir(self.folder.join(".crabsim/read-in")).unwrap().flatten().map(|entry| entry.path()).collect();
        assert_eq!(times.len(), 1, "{times:?}");
        times[0].join("code")
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"))
}

/// A version read in holds only its code module, named like the library, in the models folder
/// and crabsim's home.
fn assert_read_in(place: &Place, name: &str, version: u32) {
    for root in [&place.folder.path, &place.home.path] {
        let folder = root.join(format!("libraries/{name}/v{version}"));
        let library: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("library.json")).unwrap()).unwrap();
        assert_eq!((&library["name"], &library["version"], &library["code"]), (&json!(name), &json!(version), &json!([name])), "{library}");
        assert!(folder.join(format!("{name}.wasm")).is_file(), "{}", folder.display());
        assert!(folder.join(format!("{name}/src/lib.rs")).is_file());
        assert!(std::fs::read_to_string(folder.join(format!("{name}/Cargo.toml"))).unwrap().contains(&format!("name = \"{name}\"")));
    }
}

#[test]
fn an_older_folder_s_code_is_read_in_as_libraries_once_and_its_models_run_as_before() {
    let place = Place::older("read-in");
    let user = place.open(Source::Cli);

    assert_read_in(&place, "sorting", 1);
    assert_read_in(&place, "routing", 1);
    // The model calling the shared module names its library; the one naming `code/lib/`'s
    // version needs no change.
    assert_eq!(place.model("every-nth.json")["libraries"], json!({ "routing": 1 }));
    assert_eq!(place.model("sorting.json")["libraries"], json!({ "sorting": 1 }));
    let history = ok(&user, "get_history", json!({ "path": "every-nth.json" }));
    assert_eq!(history["entries"][0]["author"], "crabsim", "{history:#}");
    assert!(history["entries"][0]["what"].as_str().unwrap().contains("`routing` as a library"), "{history:#}");
    // What was read in is kept as it was, out of `code/`.
    let kept = place.kept();
    assert!(kept.join("lib/sorting/v1.wasm").is_file() && kept.join("routing/src/lib.rs").is_file() && kept.join("routing.wasm").is_file());
    assert!(!place.folder.join("code/lib").exists() && !place.folder.join("code/routing").exists() && !place.folder.join("code/routing.wasm").exists());

    // Both models are valid and run, and crabsim saved the changed one, so an agent changes it.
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

    // Opened again, nothing more is read in.
    std::fs::create_dir_all(place.folder.join("code/later/src")).unwrap();
    drop(place.open(Source::Cli));
    assert!(place.folder.join("code/later").is_dir());
    assert!(!place.folder.join("libraries/later").exists());
}

#[test]
fn a_shared_module_a_model_changed_outside_crabsim_calls_stays_in_code() {
    let place = Place::older("read-in-outside");
    let outside = place.folder.read("every-nth.json").replace("\"n\": 3", "\"n\": 4");
    place.folder.write("outside.json", &outside);
    let user = place.open(Source::Cli);

    // The library is there, and the model crabsim saved names it; the one changed outside crabsim
    // is left as it is, so the module stays where it reads it.
    assert_read_in(&place, "routing", 1);
    assert_eq!(place.model("every-nth.json")["libraries"], json!({ "routing": 1 }));
    assert!(place.model("outside.json").get("libraries").is_none());
    assert!(place.folder.join("code/routing.wasm").is_file() && place.folder.join("code/routing/src/lib.rs").is_file());
    let valid = ok(&user, "validate_model", json!({ "path": "outside.json" }));
    assert_eq!(valid["valid"], true, "{valid}");
}

#[test]
fn a_new_folder_is_only_marked() {
    let folder = TempFolder::new("read-in-new");
    std::fs::create_dir_all(folder.join("code/routing/src")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), folder.join("code/routing.wasm")).unwrap();
    let home = TempFolder::new("read-in-new-home");
    let mut settings = Settings::new(&folder.path, Source::Cli);
    settings.home = Some(home.path.clone());
    drop(Catalogue::open(settings).unwrap());
    assert!(folder.join(".crabsim/libraries-read-in").is_file());
    assert!(folder.join("code/routing.wasm").is_file());
    assert!(!folder.join("libraries").exists());
}
