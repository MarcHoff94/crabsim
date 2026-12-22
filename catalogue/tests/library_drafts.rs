//! Library drafts through the catalogue (ADR 0040, spec issue 339, PR A2): an agent asks once for
//! the right to edit a library, by a request with `grant`, which the user's accepting gives it with
//! its claim and makes the model's draft of the library; the code operations work on that draft;
//! the model runs on it, its runs recording the draft, and running one of their observations again
//! is refused once the draft changed; a check on a draft moves no stage.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    /// A models folder whose `line.json` uses conveyors 1, installed in crabsim's home.
    fn new(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        place.home.write("libraries/conveyors/v1/library.json", &conveyors().to_string());
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }
}

fn conveyors() -> Value {
    json!({
        "format_version": 1, "name": "conveyors", "version": 1,
        "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": "00:00:04" } }]
    })
}

const LINE: &str = r#"{"format_version":3,"libraries":{"conveyors":1},"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"conveyors/Belt","position":{"x":3,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

const LIB: &str = "use crabsim_guest::*;\n\n#[hook]\npub fn speed(object: Object) -> f64 {\n    let _ = object;\n    1.0\n}\n";

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = catalogue.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    assert_fits_its_schema(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    catalogue.call(name, input).expect_err("should be refused").to_json()
}

fn message(refusal: &Value) -> &str {
    refusal["message"].as_str().unwrap()
}

#[test]
fn an_agent_edits_a_library_s_draft_once_the_user_grants_it_while_it_holds_the_claim() {
    let place = Place::new("grant");
    let agent = place.open(Source::Mcp);
    let user = place.open(Source::Cli);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "asking to edit conveyors" }));
    let write = json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": LIB, "library": "conveyors" });

    // Without a grant, the draft's code is refused, saying how to ask.
    let ungranted = refused(&agent, "write_code", write.clone());
    assert_eq!(ungranted["kind"], "not_editor", "{ungranted}");
    assert!(message(&ungranted).contains("`grant`"), "{ungranted}");
    // A grant is asked for a library the model uses, never crabsim's.
    let unused = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "robots" }] }));
    assert!(message(&unused).contains("uses no library `robots`"), "{unused}");
    let built_in = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "crabsim" }] }));
    assert!(message(&built_in).contains("built-in"), "{built_in}");
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "the belts need a speed hook", "grant": "conveyors" }] }));
    assert_eq!(ok(&agent, "get_status", json!({ "path": "line.json", "full": true }))["requests"][0]["grant"], json!({ "library": "conveyors" }));

    // Accepted, the agent holds the grant with its claim, and the model has its draft.
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["granted"], json!({ "library": "conveyors", "draft": "libraries/conveyors/drafts/line" }), "{answered}");
    assert!(place.folder.join("libraries/conveyors/drafts/line/library.json").is_file());
    let editors = ok(&agent, "get_editors", json!({ "path": "line.json" }));
    assert_eq!(editors["files"][0]["claim"]["libraries"], json!(["conveyors"]), "{editors}");
    let library = ok(&agent, "get_library", json!({ "path": "line.json", "library": "conveyors" }));
    assert_eq!(library["draft"], "libraries/conveyors/drafts/line", "{library}");

    // Now it writes the draft's code: the module is named like the library, and the library
    // lists it.
    let other_module = refused(&agent, "write_code", json!({ "path": "line.json", "module": "belts", "file": "src/lib.rs", "text": LIB, "library": "conveyors" }));
    assert!(message(&other_module).contains("named like the library"), "{other_module}");
    let written = ok(&agent, "write_code", write.clone());
    assert_eq!(written["file"], "libraries/conveyors/drafts/line/conveyors/src/lib.rs", "{written}");
    assert_eq!(written["new_module"], true);
    let draft: Value = serde_json::from_str(&place.folder.read("libraries/conveyors/drafts/line/library.json")).unwrap();
    assert_eq!(draft["code"], json!(["conveyors"]), "{draft}");
    ok(&agent, "edit_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "edits": [{ "old": "1.0", "new": "2.0" }], "library": "conveyors" }));
    let undone = ok(&agent, "undo_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "library": "conveyors" }));
    assert_eq!(undone["stepped"].as_array().unwrap().len(), 1, "{undone}");

    // get_code lists the draft among the model's libraries; another agent reads neither the
    // model's own code nor its draft.
    let code = ok(&agent, "get_code", json!({ "path": "line.json" }));
    let listed = code["modules"].as_array().unwrap().iter().find(|module| module["module"] == "conveyors").expect("the draft's module");
    assert_eq!(listed["draft"], true, "{code}");
    let source = ok(&agent, "get_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs" }));
    assert_eq!(source["source"]["text"], LIB, "{source}");
    let stranger = place.open(Source::Mcp);
    let other = refused(&stranger, "get_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs" }));
    assert_eq!(other["kind"], "not_editor", "{other}");

    // The grant ends with the claim.
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "again" }));
    let ended = refused(&agent, "write_code", write.clone());
    assert!(message(&ended).contains("`grant`"), "{ended}");

    // The user edits a draft without a grant, and asking one is an agent's alone.
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    ok(&user, "edit_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "edits": [{ "old": "1.0", "new": "3.0" }], "library": "conveyors" }));
    let users = refused(&user, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "x", "grant": "conveyors" }] }));
    assert!(message(&users).contains("without a grant"), "{users}");
}

#[test]
fn a_grant_is_refused_once_the_agent_that_asked_no_longer_holds_the_model() {
    let place = Place::new("gone");
    let agent = place.open(Source::Mcp);
    let user = place.open(Source::Cli);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    let refusal = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert!(message(&refusal).contains("holds `line.json`'s claim now"), "{refusal}");
    assert!(!place.folder.join("libraries/conveyors/drafts").exists());
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "decline", "comment": "later" }));
}

#[test]
fn a_model_runs_on_its_draft_and_its_runs_say_so() {
    let place = Place::new("runs");
    let user = place.open(Source::Cli);
    // A grant makes the draft; here the draft's Belt takes 9 seconds.
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    let draft_folder = "libraries/conveyors/drafts/line";
    let mut draft = conveyors();
    draft["classes"][0]["attributes"]["process_time"] = json!("00:00:09");
    place.folder.write(&format!("{draft_folder}/library.json"), &draft.to_string());
    let belt = ok(&user, "get_attributes", json!({ "path": "line.json", "target": { "instance": "Work" } }));
    assert!(belt.to_string().contains("00:00:09"), "the model reads its draft: {belt}");

    // A run records the draft and says its results come from one.
    ok(&user, "start_run", json!({ "model": "line.json", "length": "10min", "deterministic": true }));
    user.wait_for_runs();
    let results = ok(&user, "run_results", json!({ "run": "run-1" }));
    assert_eq!(results["drafts"], json!(["conveyors"]), "{results}");
    let stored = ok(&user, "query_results", json!({ "sql": "SELECT library, version, draft_hash IS NOT NULL FROM run_libraries" }));
    assert_eq!(stored["rows"], json!([["conveyors", 1, 1]]), "{stored}");
    ok(&user, "get_decisions", json!({ "run": "run-1", "object": "Work" }));

    // Once the draft changed, its observations aren't run again as if they hadn't.
    place.folder.write(&format!("{draft_folder}/notes.md"), "changed\n");
    let changed = refused(&user, "get_decisions", json!({ "run": "run-1", "object": "Work" }));
    assert!(message(&changed).contains("changed since"), "{changed}");
}

#[test]
fn a_check_on_a_library_draft_shows_its_verdicts_and_moves_no_stage() {
    let place = Place::new("stage");
    let user = place.open(Source::Cli);
    let mut line: Value = serde_json::from_str(LINE).unwrap();
    line["expectations"] = json!([{ "id": "busy", "text": "Work.working_share since start >= 10%" }]);
    ok(&user, "write_model", json!({ "path": "line.json", "text": line.to_string(), "overwrite": true }));
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    // Releasing the model verifies it, on its draft.
    let released = ok(&agent, "release_model", json!({ "path": "line.json" }));
    assert!(!released["verification"].as_array().unwrap().is_empty(), "{released}");
    agent.wait_for_runs();
    let status = ok(&user, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["stage"], "draft", "{status:#}");
    assert!(status["verification"]["summary"].as_str().unwrap().starts_with("met on a library draft"), "{status:#}");
}
