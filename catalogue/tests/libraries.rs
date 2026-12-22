//! Libraries (spec issue 156, PR 3b-3): an agent proposes publishing a module of its model's own
//! code as a request, the user's acceptance freezes its sources as the library's next version in
//! `code/lib/<library>/v<N>/` and builds it, a model uses a version in `libraries`, which only the
//! user changes (ADR 0040), and only the user removes a version, the models folder keeping its
//! copy while a model names it.

mod common;

use common::TempFolder;
use crabsim_catalogue::rust;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};
use std::path::Path;

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Split","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Split","exit":1,"entrance":1},
  {"from":"Split","to":"Out","exit":1,"entrance":1}]}"#;

const ROUTING: &str = "use crabsim_guest::*;\n\nhook! {\n    /// Sends every MU on as the Station would.\n    fn pass(_call: Call, every: Int) -> Answer {\n        let _ = every;\n        Answer::Default\n    }\n}\n";

/// A models folder and crabsim's own folder beside it, with catalogues on them.
struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place.open(Source::Cli).call("write_model", json!({ "path": "other.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    common::assert_fits_unless_edited(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    common::call(catalogue, name, input).expect_err("should be refused").to_json()
}

/// The agent writes module `routing` into `line.json`'s own code and proposes it as `library`.
fn propose(agent: &Catalogue, library: &str) -> Value {
    ok(agent, "claim_model", json!({ "path": "line.json", "goal": "share routing", "doing": "publishing it" }));
    ok(agent, "write_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": ROUTING }));
    ok(
        agent,
        "edit_model",
        json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "other lines route alike", "publish": { "module": "routing", "library": library } }] }),
    )
}

fn request_of(catalogue: &Catalogue, id: &str) -> Value {
    let status = ok(catalogue, "get_status", json!({ "path": "line.json", "full": true }));
    status["requests"].as_array().unwrap().iter().find(|request| request["id"] == id).cloned().unwrap_or_else(|| panic!("no request {id} in {status}"))
}

#[test]
fn accepting_a_request_to_publish_freezes_the_module_as_the_next_version() {
    let place = Place::new("publish");
    let agent = place.open(Source::Mcp);
    propose(&agent, "sorting");
    assert_eq!(request_of(&agent, "r1")["publish"], json!({ "module": "routing", "library": "sorting", "version": 1 }));
    let text = std::fs::read_to_string(place.folder.join("line.json")).unwrap();
    assert!(text.contains(r#""publish": {"#), "{text}");

    // A second proposal while the first waits takes the version after it.
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "again", "publish": { "module": "routing", "library": "sorting" } }] }));
    assert_eq!(request_of(&agent, "r2")["publish"]["version"], 2);

    // Only the model's own modules are published, and only under a library's name.
    let missing = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "module": "nothing" } }] }));
    assert!(missing["message"].as_str().unwrap().contains("no module `nothing`"), "{missing}");
    let badly_named = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "module": "routing", "library": "Sorting" } }] }));
    assert!(badly_named["message"].as_str().unwrap().contains("isn't a library's name"), "{badly_named}");

    // The user accepts: the sources are frozen as a library version (ADR 0040), the module named
    // like the library, in the models folder and crabsim's home, unbuilt while Rust isn't
    // installed.
    let user = place.open(Source::Cli);
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["published"], json!({ "library": "sorting", "version": 1, "built": false }));
    for root in [&place.folder.path, &place.home.path] {
        let version = root.join("libraries/sorting/v1");
        assert_eq!(std::fs::read_to_string(version.join("sorting/src/lib.rs")).unwrap(), ROUTING);
        assert!(std::fs::read_to_string(version.join("sorting/Cargo.toml")).unwrap().contains("name = \"sorting\""));
        let library: Value = serde_json::from_str(&std::fs::read_to_string(version.join("library.json")).unwrap()).unwrap();
        assert_eq!((&library["name"], &library["version"], &library["code"]), (&json!("sorting"), &json!(1), &json!(["sorting"])), "{library}");
    }
    assert!(!place.folder.join("code/lib").exists());

    // Accepting r2 publishes version 2; a version taken meanwhile is refused and left waiting.
    std::fs::create_dir_all(place.folder.join("code/lib/sorting/v2")).unwrap();
    let taken = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
    assert!(taken["message"].as_str().unwrap().contains("has a version 2 already"), "{taken}");
    assert_eq!(request_of(&user, "r2")["state"], "waiting");

    // A model naming a version that isn't built yet, or isn't there, has a problem saying so.
    let missing = LINE.replacen("{\"format_version\":3,", "{\"format_version\":3,\"libraries\":{\"nothing\":3},", 1);
    ok(&user, "write_model", json!({ "path": "other.json", "text": missing, "overwrite": true }));
    let problems = ok(&user, "validate_model", json!({ "path": "other.json" }));
    assert!(problems.to_string().contains("library `nothing` version 3 isn't installed"), "{problems}");
    let naming = LINE.replacen("{\"format_version\":3,", "{\"format_version\":3,\"libraries\":{\"sorting\":1},", 1);
    ok(&user, "write_model", json!({ "path": "other.json", "text": naming, "overwrite": true }));
    let problems = ok(&user, "validate_model", json!({ "path": "other.json" }));
    assert!(problems.to_string().contains("has no built code module"), "{problems}");

    // Every agent reads the libraries a model uses, with their versions, and only those (ADR 0040).
    let other = place.open(Source::Mcp);
    let code = ok(&other, "get_code", json!({ "path": "other.json", "module": "sorting" }));
    let library = code["modules"].as_array().unwrap().iter().find(|module| module["module"] == "sorting" && module["version"] == 1).cloned().unwrap_or_else(|| panic!("{code}"));
    assert!(library["problem"].as_str().unwrap().contains("not built yet"), "{library}");
    let source = ok(&other, "get_code", json!({ "path": "other.json", "module": "sorting", "version": 1, "file": "src/lib.rs" }));
    assert_eq!(source["source"]["text"], ROUTING);
    let nowhere = ok(&other, "get_code", json!({}));
    assert!(!nowhere.to_string().contains("sorting"), "{nowhere}");

    // Only the user removes a version, and the models folder keeps it while a model names it.
    let by_agent = refused(&other, "remove_library", json!({ "library": "sorting", "version": 1 }));
    assert!(by_agent["message"].as_str().unwrap().contains("only for the user"), "{by_agent}");
    let named = ok(&user, "remove_library", json!({ "library": "sorting", "version": 1 }));
    assert_eq!(named["removed_from_folder"], false, "{named}");
    assert!(named["kept"].as_str().unwrap().contains("uses `sorting` version 1"), "{named}");
    assert!(place.folder.join("libraries/sorting/v1").exists());
    // A version kept beside another, or used in place of one, is named too (ADR 0040, PR M4).
    for libraries in ["{\"sorting\":{\"version\":2,\"kept\":[1]}}", "{\"sorting\":2,\"tools\":{\"version\":1,\"uses\":{\"sorting\":1}}}"] {
        let naming = LINE.replacen("{\"format_version\":3,", &format!("{{\"format_version\":3,\"libraries\":{libraries},"), 1);
        ok(&user, "write_model", json!({ "path": "other.json", "text": naming, "overwrite": true }));
        let named = ok(&user, "remove_library", json!({ "library": "sorting", "version": 1 }));
        assert_eq!(named["removed_from_folder"], false, "{libraries}: {named}");
    }
    ok(&user, "write_model", json!({ "path": "other.json", "text": LINE, "overwrite": true }));
    let removed = ok(&user, "remove_library", json!({ "library": "sorting", "version": 1 }));
    assert_eq!(removed["removed_from_folder"], true, "{removed}");
    assert_eq!(removed["left"], json!([2]));
    assert!(!place.folder.join("libraries/sorting/v1").exists());
}

#[test]
fn an_agent_cant_change_what_an_answered_request_publishes() {
    let place = Place::new("publish-answered");
    let agent = place.open(Source::Mcp);
    propose(&agent, "sorting");
    let user = place.open(Source::Cli);
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "decline", "comment": "not yet" }));
    let text = std::fs::read_to_string(place.folder.join("line.json")).unwrap();
    let changed = text.replace(r#""library": "sorting""#, r#""library": "other""#);
    let refusal = refused(&agent, "write_model", json!({ "path": "line.json", "text": changed, "overwrite": true }));
    assert!(refusal["message"].as_str().unwrap().contains("which the user answered"), "{refusal}");
}

/// An install of the Rust this checkout builds with, as crabsim's own would be.
#[cfg(unix)]
fn install_this_rust(home: &Path) -> bool {
    let Ok(output) = std::process::Command::new("rustc").args(["--print", "sysroot"]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return false };
    let sysroot = std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if !sysroot.join("lib/rustlib/wasm32-unknown-unknown").is_dir() || !sysroot.join("bin/cargo").is_file() {
        return false;
    }
    let root = rust::Toolchain::folder(home);
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&sysroot, root.join("sysroot")).unwrap();
    rust::finish(&root).unwrap();
    true
}

#[cfg(unix)]
#[test]
fn a_published_library_is_built_and_another_model_runs_with_it() {
    let place = Place::new("publish-built");
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let agent = place.open(Source::Mcp);
    propose(&agent, "sorting");
    let user = place.open(Source::Cli);
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["published"]["built"], true, "{answered}");
    assert!(place.folder.join("libraries/sorting/v1/sorting.wasm").is_file());
    assert!(place.home.join("libraries/sorting/v1/sorting.wasm").is_file());

    // Another model uses it, which the user writes (an agent proposes it by a request), and an
    // agent runs it.
    let naming = LINE.replacen("{\"format_version\":3,", "{\"format_version\":3,\"libraries\":{\"sorting\":1},", 1).replace(
        r#""process_time":"5"}"#,
        r#""process_time":"5","distribution":{"code":{"function":"sorting.pass","with":{"every":2}},"default":"round_robin"}}"#,
    );
    ok(&user, "write_model", json!({ "path": "other.json", "text": naming, "overwrite": true }));
    let code = ok(&agent, "get_code", json!({ "path": "other.json", "module": "sorting" }));
    assert_eq!(code["modules"][0]["functions"][0]["function"], "sorting.pass", "{code}");
    let other = place.open(Source::Mcp);
    ok(&other, "claim_model", json!({ "path": "other.json", "goal": "route", "doing": "using sorting" }));
    let run = ok(&other, "start_run", json!({ "model": "other.json", "length": "1h" }));
    assert!(run["run"].is_string());
    other.wait_for_runs();
    ok(&other, "release_model", json!({ "path": "other.json" }));
    other.wait_for_runs();

    // A model whose own code has a module of the library's name can't name it.
    let clash = LINE.replacen("{\"format_version\":3,", "{\"format_version\":3,\"libraries\":{\"routing\":1},", 1);
    std::fs::create_dir_all(place.folder.join("code/lib/routing/v1")).unwrap();
    ok(&user, "write_model", json!({ "path": "other.json", "text": clash, "overwrite": true }));
    std::fs::create_dir_all(place.folder.join("code/models/other/routing/src")).unwrap();
    let problems = ok(&user, "validate_model", json!({ "path": "other.json" }));
    assert!(problems.to_string().contains("would be ambiguous"), "{problems}");
}
