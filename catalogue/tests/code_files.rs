//! Each model's own code (spec issue 156, PR 3b): its modules' sources in
//! `code/models/<model>/`, written, edited, undone and adopted under the model's claim, read only
//! by the user and the agent holding it, used by its hooks ahead of the shared modules, and copied
//! with the model.

mod common;

use common::Setup;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Out","class":"Drain","position":{"x":5,"y":0}}],"connections":[
  {"from":"In","to":"Out","exit":1,"entrance":1}]}"#;

fn with_line(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup
}

fn agent(setup: &Setup) -> Catalogue {
    Catalogue::open(Settings::new(&setup.folder.path, Source::Mcp)).unwrap()
}

fn kind(result: Result<Value, crabsim_catalogue::OperationError>) -> String {
    result.expect_err("should be refused").to_json()["kind"].as_str().unwrap_or_default().to_string()
}

#[test]
fn the_first_file_makes_the_module_with_crabsims_cargo_toml_and_get_code_lists_it_as_the_models_own() {
    let setup = with_line("first-file");
    let written = setup.ok("write_code", json!({ "path": "line.json", "module": "sorting", "file": "src/rules.rs", "text": "pub fn rule() {}\n" }));
    assert_eq!(written["file"], "code/models/line/sorting/src/rules.rs");
    assert_eq!(written["new_module"], true);
    let manifest = std::fs::read_to_string(setup.folder.join("code/models/line/sorting/Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"sorting\"") && manifest.contains("crabsim-guest"), "{manifest}");
    assert!(std::fs::read_to_string(setup.folder.join("code/models/line/sorting/src/lib.rs")).unwrap().contains("use crabsim_guest::*;"));
    let got = setup.ok("get_code", json!({ "path": "line.json" }));
    let module = &got["modules"][0];
    assert_eq!((module["module"].as_str(), module["own"].as_bool()), (Some("sorting"), Some(true)));
    assert_eq!(module["sources"], json!(["Cargo.toml", "src/lib.rs", "src/rules.rs"]));
    let source = setup.ok("get_code", json!({ "path": "line.json", "module": "sorting", "file": "src/rules.rs" }));
    assert_eq!(source["source"]["text"], "pub fn rule() {}\n");
    // Without the model, the shared code alone, which a model's own code isn't part of.
    assert!(setup.ok("get_code", json!({}))["modules"].as_array().is_none_or(Vec::is_empty));
}

#[test]
fn names_and_files_are_checked_and_cargo_toml_is_crabsims() {
    let setup = with_line("names");
    let refused = |module: &str, file: &str| setup.err("write_code", json!({ "path": "line.json", "module": module, "file": file, "text": "" }))["message"].as_str().unwrap().to_string();
    assert!(refused("Sorting", "src/lib.rs").contains("isn't a module's name"));
    assert!(refused("sorting", "Cargo.toml").contains("crabsim writes and keeps `Cargo.toml`"));
    assert!(refused("sorting", "src/../../escape.rs").contains("isn't a source file"));
    assert!(refused("sorting", "build.rs").contains("isn't a source file"));
}

#[test]
fn edits_replace_text_found_once_and_undo_takes_them_back() {
    let setup = with_line("edit-undo");
    setup.ok("write_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "text": "fn a() {}\nfn b() {}\n" }));
    let edited = setup.ok("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "fn b", "new": "fn c" }] }));
    let file = setup.folder.join("code/models/line/sorting/src/lib.rs");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn a() {}\nfn c() {}\n");
    let twice = setup.err("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "fn ", "new": "pub fn " }] }));
    assert!(twice["message"].as_str().unwrap().contains("2 times"), "{twice}");
    let stale = setup.err("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "fn a", "new": "fn z" }], "expected_hash": "nope" }));
    assert_eq!(stale["kind"], "conflict");
    let undone = setup.ok("undo_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs" }));
    assert_ne!(undone["file_hash"], edited["file_hash"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn a() {}\nfn b() {}\n");
    setup.ok("undo_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "redo": true }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn a() {}\nfn c() {}\n");
}

#[test]
fn a_change_outside_crabsim_is_refused_until_adopted_and_undo_takes_it_back() {
    let setup = with_line("outside");
    setup.ok("write_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "text": "fn a() {}\n" }));
    setup.ok("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "a", "new": "b" }] }));
    let file = setup.folder.join("code/models/line/sorting/src/lib.rs");
    std::fs::write(&file, "fn from_an_editor() {}\n").unwrap();
    let refused = setup.err("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "fn", "new": "pub fn" }] }));
    assert_eq!(refused["kind"], "changed_outside");
    setup.ok("adopt_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs" }));
    setup.ok("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "fn", "new": "pub fn" }] }));
    setup.ok("undo_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "steps": 2 }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn b() {}\n", "the adoption is a step of its own");
}

#[test]
fn only_the_agent_holding_the_models_claim_reads_and_changes_its_code() {
    let setup = with_line("claims");
    setup.ok("write_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "text": "fn a() {}\n" }));
    let first = agent(&setup);
    let second = agent(&setup);
    let write = json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "text": "fn mine() {}\n" });
    assert_eq!(kind(first.call("write_code", write.clone())), "not_editor", "no claim, no change");
    assert_eq!(kind(first.call("get_code", json!({ "path": "line.json" }))), "not_editor", "no claim, no reading either");
    first.call("claim_model", json!({ "path": "line.json", "goal": "route by class", "doing": "writing hooks" })).unwrap();
    first.call("get_code", json!({ "path": "line.json" })).unwrap();
    first.call("write_code", write.clone()).unwrap();
    assert_eq!(kind(second.call("get_code", json!({ "path": "line.json" }))), "not_editor");
    assert_eq!(kind(second.call("write_code", write)), "not_editor");
    // The user reads it whoever holds the model, and changes it only by taking over.
    setup.ok("get_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs" }));
    assert_eq!(setup.err("edit_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "mine", "new": "yours" }] }))["kind"], "not_editor");
}

#[test]
fn a_models_hooks_use_its_own_module_ahead_of_the_shared_one() {
    let setup = with_line("own-first");
    let mut model: Value = serde_json::from_str(LINE).unwrap();
    model["instances"][0]["attributes"]["distribution"] = json!({ "code": { "function": "routing.pass" } });
    setup.ok("write_model", json!({ "path": "line.json", "text": model.to_string(), "overwrite": true }));
    let problems = setup.ok("validate_model", json!({ "path": "line.json" }));
    assert!(problems["problems"].to_string().contains("no file code/routing.wasm"), "{problems}");
    // Its own folder holds it.
    std::fs::create_dir_all(setup.folder.join("code/models/line")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), setup.folder.join("code/models/line/routing.wasm")).unwrap();
    let problems = setup.ok("validate_model", json!({ "path": "line.json" }));
    assert_eq!(problems["problems"], json!([]), "{problems}");
    // Another model naming it doesn't see it.
    setup.ok("write_model", json!({ "path": "other.json", "text": model.to_string() }));
    assert!(setup.ok("validate_model", json!({ "path": "other.json" }))["problems"].to_string().contains("no file code/routing.wasm"));
}

#[test]
fn a_copy_of_a_model_takes_its_code_along() {
    let setup = with_line("copy");
    setup.ok("write_code", json!({ "path": "line.json", "module": "sorting", "file": "src/lib.rs", "text": "fn a() {}\n" }));
    let copied = setup.ok("copy_model", json!({ "from": "line.json", "to": "plant/variant.json" }));
    assert_eq!(copied["code_copied"], true);
    assert_eq!(std::fs::read_to_string(setup.folder.join("code/models/plant/variant/sorting/src/lib.rs")).unwrap(), "fn a() {}\n");
    // crabsim's own there, so it can be edited at once.
    setup.ok("edit_code", json!({ "path": "plant/variant.json", "module": "sorting", "file": "src/lib.rs", "edits": [{ "old": "a", "new": "b" }] }));
}
