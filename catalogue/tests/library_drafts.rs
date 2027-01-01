//! Library drafts through the catalogue (ADR 0040, spec issue 339, PR A2): an agent asks once for
//! the right to edit a library, by a request with `grant`, which the user's accepting gives it with
//! its claim and makes the model's draft of the library; the code operations work on that draft;
//! the model runs on it, its runs recording the draft, and running one of their observations again
//! is refused once the draft changed; a check on a draft leaves its scenario unmet.

mod common;

use common::{TempFolder, TempProject};
use crabsim_catalogue::{Catalogue, Source};
use serde_json::{json, Value};

struct Place {
    folder: TempProject,
    home: TempFolder,
}

impl Place {
    /// A models folder whose `line.json` uses conveyors 1, installed in crabsim's home.
    fn new(name: &str) -> Place {
        let home = TempFolder::new(&format!("{name}-home"));
        let place = Place { folder: TempProject::with_home(name, &home), home };
        place.home.write("libraries/conveyors/v1/library.json", &conveyors().to_string());
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        self.folder.open(source)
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
    assert!(place.folder.has("libraries/conveyors/drafts/line/library.json"));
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
    assert!(!place.folder.has("libraries/conveyors/drafts"));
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
fn a_check_on_a_library_draft_shows_its_verdicts_and_meets_no_scenario() {
    let place = Place::new("scenario");
    let user = place.open(Source::Cli);
    let mut line: Value = serde_json::from_str(LINE).unwrap();
    line["expectations"] = json!([{ "id": "busy", "text": "Work.working_share since start >= 10%" }]);
    ok(&user, "write_model", json!({ "path": "line.json", "text": line.to_string(), "overwrite": true }));
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    // Releasing the model checks it, on its draft.
    let released = ok(&agent, "release_model", json!({ "path": "line.json" }));
    assert!(!released["checks"].as_array().is_none_or(Vec::is_empty), "{released}");
    agent.wait_for_runs();
    let status = ok(&user, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["summary"], "0 of 1 scenario met", "{status:#}");
    assert!(status["scenarios"][0]["summary"].as_str().unwrap().starts_with("met on a library draft"), "{status:#}");
}

#[test]
fn accepting_a_request_to_publish_a_draft_makes_it_the_next_version_and_moves_the_model_to_it() {
    let place = Place::new("publish-draft");
    let agent = place.open(Source::Mcp);
    let user = place.open(Source::Cli);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "drafting conveyors" }));

    // Without a draft, there is nothing to publish; and a publish entry names a module or a library.
    let no_draft = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "library": "conveyors" } }] }));
    assert!(message(&no_draft).contains("no draft of library `conveyors`"), "{no_draft}");
    let nothing = refused(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": {} }] }));
    assert!(message(&nothing).contains("give the `module`"), "{nothing}");

    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "a speed hook", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": LIB, "library": "conveyors" }));

    // A table noting a CSV file of this folder, which the published version leaves out.
    let mut draft: Value = serde_json::from_str(&place.folder.read("libraries/conveyors/drafts/line/library.json")).unwrap();
    draft["classes"].as_array_mut().unwrap().push(json!({ "name": "Pauses", "parent": "List", "attributes": { "rows": [1], "csv_file": "C:/plant/pauses.csv" } }));
    place.folder.write("libraries/conveyors/drafts/line/library.json", &draft.to_string());

    // The agent proposes publishing its draft: the next version, after those installed.
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "other lines want the hook", "publish": { "library": "conveyors" } }] }));
    let status = ok(&agent, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][1]["publish"], json!({ "library": "conveyors", "version": 2 }), "{status}");

    // Accepted, the draft is version 2, in the models folder and crabsim's home, and the model
    // uses it, its draft gone.
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
    assert_eq!(answered["published"], json!({ "library": "conveyors", "version": 2, "built": false, "from_draft": true }), "{answered}");
    for root in [user.project().tree().clone(), crabsim_model::TreeFolder::from(place.home.path.clone())] {
        let version = root.folder("libraries/conveyors/v2");
        let library: Value = serde_json::from_str(&version.read_text("library.json").unwrap()).unwrap();
        assert_eq!((&library["version"], &library["code"]), (&json!(2), &json!(["conveyors"])), "{library}");
        assert_eq!(library["classes"][0]["name"], "Belt", "{library}");
        assert_eq!(library["classes"][1]["attributes"], json!({ "rows": [1] }), "{library}");
        assert_eq!(version.read_text("conveyors/src/lib.rs").unwrap(), LIB);
    }
    assert!(!place.folder.has("libraries/conveyors/drafts/line"));
    let model: Value = serde_json::from_str(&place.folder.read("line.json")).unwrap();
    assert_eq!(model["libraries"], json!({ "conveyors": 2 }), "{model}");
    ok(&user, "validate_model", json!({ "path": "line.json" }));

    // Version 1 stays as it was, and publishing again takes version 3.
    let first: Value = serde_json::from_str(&place.home.read("libraries/conveyors/v1/library.json")).unwrap();
    assert_eq!(first["version"], 1);
    ok(&agent, "edit_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "edits": [{ "old": "1.0", "new": "2.0" }], "library": "conveyors" }));
    // Moving the model is a change the agent reads before its next.
    let again = json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "faster", "publish": { "library": "conveyors" } }] });
    let unread = refused(&agent, "edit_model", again.clone());
    assert!(message(&unread).contains("changed since your last change or read"), "{unread}");
    ok(&agent, "read_model", json!({ "path": "line.json" }));
    ok(&agent, "edit_model", again);
    let status = ok(&agent, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][2]["publish"]["version"], 3, "{status}");
}

#[test]
fn a_draft_that_cant_be_read_isnt_published() {
    let place = Place::new("publish-unpublished");
    let agent = place.open(Source::Mcp);
    let user = place.open(Source::Cli);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "drafting conveyors" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "library": "conveyors" } }] }));
    let mut draft = conveyors();
    draft["libraries"] = json!({ "robots": 7 });
    place.folder.write("libraries/conveyors/drafts/line/library.json", &draft.to_string());

    let refusal = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
    assert!(refusal.to_string().contains("`robots` version 7 isn't installed"), "{refusal}");
    assert!(place.folder.has("libraries/conveyors/drafts/line/library.json"));
    assert!(!place.folder.has("libraries/conveyors/v2"));
    assert!(!place.home.join("libraries/conveyors/v2").exists());
    let model: Value = serde_json::from_str(&place.folder.read("line.json")).unwrap();
    assert_eq!(model["libraries"], json!({ "conveyors": 1 }), "{model}");
}

#[test]
fn a_copy_of_a_model_takes_its_library_drafts_along() {
    let place = Place::new("copy-drafts");
    let agent = place.open(Source::Mcp);
    let user = place.open(Source::Cli);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "drafting conveyors" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": LIB, "library": "conveyors" }));

    // Another agent, which reads neither the model's code nor its drafts, copies the model alone.
    let stranger = place.open(Source::Mcp);
    let alone = ok(&stranger, "copy_model", json!({ "from": "line.json", "to": "stranger.json" }));
    assert!(alone.get("drafts_copied").is_none(), "{alone}");
    assert!(!place.folder.has("libraries/conveyors/drafts/stranger"));

    // The agent holding it copies its drafts too, so the copy runs on them.
    let copied = ok(&agent, "copy_model", json!({ "from": "line.json", "to": "variant.json" }));
    assert_eq!(copied["drafts_copied"], json!(["conveyors"]), "{copied}");
    assert_eq!(place.folder.read("libraries/conveyors/drafts/variant/conveyors/src/lib.rs"), LIB);
    let library = ok(&agent, "get_library", json!({ "path": "variant.json", "library": "conveyors" }));
    assert_eq!(library["draft"], "libraries/conveyors/drafts/variant", "{library}");
}

/// The draft of `line/night.json` is inside the folder of `line.json`'s.
#[test]
fn a_model_in_a_folder_called_as_another_keeps_its_draft_whatever_happens_to_the_others() {
    let place = Place::new("nested");
    let user = place.open(Source::Cli);
    let drafts = "libraries/conveyors/drafts";
    let set = |path: &str, time: &str| json!({ "path": path, "library": "conveyors", "values": [{ "name": "Belt", "attribute": "process_time", "value": time }] });
    ok(&user, "copy_model", json!({ "from": "line.json", "to": "line/night.json" }));
    ok(&user, "set_class_values", set("line/night.json", "00:00:07"));
    let night = place.folder.read(&format!("{drafts}/line/night/library.json"));
    let is_night = || assert_eq!(place.folder.read(&format!("{drafts}/line/night/library.json")), night);

    // Refused, then made, undone, redone, thrown away and brought back.
    refused(&user, "set_class_values", json!({ "path": "line.json", "library": "conveyors", "values": [{ "name": "Lift", "attribute": "process_time", "value": "5" }] }));
    is_night();
    assert!(!place.folder.has(&format!("{drafts}/line/library.json")));
    ok(&user, "set_class_values", set("line.json", "00:00:05"));
    is_night();
    ok(&user, "undo_model", json!({ "path": "line.json" }));
    ok(&user, "redo_model", json!({ "path": "line.json" }));
    ok(&user, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    is_night();
    ok(&user, "undo_model", json!({ "path": "line.json" }));
    assert!(place.folder.read(&format!("{drafts}/line/library.json")).contains("00:00:05"));
    is_night();
    // A copy takes line.json's draft along, into a folder holding another model's too.
    ok(&user, "copy_model", json!({ "from": "line/night.json", "to": "spare/night.json" }));
    assert_eq!(ok(&user, "copy_model", json!({ "from": "line.json", "to": "spare.json" }))["drafts_copied"], json!(["conveyors"]));
    ok(&user, "delete_model", json!({ "path": "line.json" }));
    is_night();
}

#[test]
fn a_code_change_that_is_refused_leaves_no_draft_behind() {
    let place = Place::new("refused-code");
    let user = place.open(Source::Cli);
    let code = |rest: Value| {
        let mut input = json!({ "path": "line.json", "library": "conveyors", "module": "conveyors", "file": "src/lib.rs" });
        input.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        input
    };
    let draft = "libraries/conveyors/drafts/line";
    let history = || ok(&user, "get_history", json!({ "path": "line.json" }));
    let none = |history_was: &Value| {
        refused(&user, "edit_code", code(json!({ "edits": [{ "old": "a", "new": "b" }] })));
        refused(&user, "write_code", code(json!({ "text": LIB, "expected_hash": "0000" })));
        refused(&user, "undo_code", code(json!({})));
        assert!(!place.folder.has(draft));
        assert_eq!(history(), *history_was);
    };
    none(&history());
    // Nor one made again after the last was thrown away, nor its step in the model's history.
    ok(&user, "write_code", code(json!({ "text": LIB })));
    ok(&user, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    none(&history());
    // Made again it is a step of its own, before the one that lists the module.
    ok(&user, "write_code", code(json!({ "text": LIB })));
    let entries = history();
    let said: Vec<&str> = entries["entries"].as_array().unwrap().iter().take(3).map(|entry| entry["what"].as_str().unwrap()).collect();
    assert_eq!(said, ["add the code module of library conveyors", "draft library conveyors again", "throw away the draft of library conveyors"]);
    ok(&user, "undo_model", json!({ "path": "line.json", "steps": 3 }));
    assert!(place.folder.has(&format!("{draft}/library.json")));
}

/// The draft of conveyors the model has, holding Belt, which takes 4 seconds, and the class `name`,
/// which takes `seconds`.
fn write_draft(place: &Place, name: &str, seconds: u32) {
    let mut draft = conveyors();
    draft["classes"].as_array_mut().unwrap().push(json!({ "name": name, "parent": "Station", "attributes": { "process_time": format!("00:00:{seconds:02}") } }));
    place.folder.write("libraries/conveyors/drafts/line/library.json", &draft.to_string());
}

/// An agent asks to edit conveyors and the user grants it, which makes the model's draft.
fn grant_draft(place: &Place, user: &Catalogue) {
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "grant": "conveyors" }] }));
    ok(user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    agent.wait_for_runs();
}

/// `LINE` with a line to judge it by, its `Work` of the class `class`.
fn judged_line(class: &str) -> String {
    let mut line: Value = serde_json::from_str(LINE).unwrap();
    line["instances"][1]["class"] = json!(class);
    line["expectations"] = json!([{ "id": "busy", "text": "Work.working_share since start >= 10%" }]);
    line.to_string()
}

#[test]
fn a_run_on_a_draft_is_read_as_it_ran_whatever_became_of_the_draft() {
    let place = Place::new("as-it-ran");
    let user = place.open(Source::Cli);
    grant_draft(&place, &user);
    write_draft(&place, "Fast", 9);
    ok(&user, "write_model", json!({ "path": "line.json", "text": judged_line("conveyors/Fast"), "overwrite": true }));
    let started = ok(&user, "run_scenarios", json!({ "path": "line.json", "names": ["Without breakdowns"] }));
    let run = started["runs"][0]["run"].clone();
    // An experiment with a variant, for its table.
    let experiment = ok(&user, "start_run", json!({ "model": "line.json", "length": "10min", "deterministic": true, "variants": [{ "label": "b", "commands": "set In.interval 20" }] }))["run"].clone();
    user.wait_for_runs();
    let read = || {
        vec![
            ok(&user, "run_results", json!({ "run": run })),
            ok(&user, "compare_runs", json!({ "a": run, "b": run, "objects": ["Work"] })),
            ok(&user, "find_bottleneck", json!({ "run": run })),
            ok(&user, "describe_model", json!({ "run": run })),
            ok(&user, "query_model", json!({ "run": run, "query": { "kind": "downstream", "name": "In" } })),
            ok(&user, "experiment_table", json!({ "run": experiment })),
        ]
    };
    let status = || ok(&user, "get_status", json!({ "path": "line.json", "full": true }))["scenarios"][0]["verdict"].clone();
    let as_it_ran = read();
    assert_eq!(as_it_ran[0]["expectations"][0]["verdict"], "met", "{}", as_it_ran[0]);
    assert_eq!(status(), "met");

    // Its class renamed in the draft, then the draft published as it was: the run is read as before.
    write_draft(&place, "Quick", 9);
    assert_eq!(read(), as_it_ran);
    assert_eq!(status(), "met");
    write_draft(&place, "Fast", 9);
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "publishing" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "x", "publish": { "library": "conveyors" } }] }));
    let requests = ok(&user, "get_status", json!({ "path": "line.json", "full": true }))["requests"].clone();
    let request = requests.as_array().unwrap().last().unwrap()["id"].clone();
    ok(&user, "answer_request", json!({ "path": "line.json", "request": request, "answer": "accept" }));
    assert!(!place.folder.has("libraries/conveyors/drafts/line"));
    assert_eq!(read(), as_it_ran);
    assert_eq!(status(), "met");
}

#[test]
fn a_draft_made_after_a_run_is_not_taken_for_what_it_ran_on() {
    let place = Place::new("made-after");
    let user = place.open(Source::Cli);
    ok(&user, "write_model", json!({ "path": "line.json", "text": judged_line("conveyors/Belt"), "overwrite": true }));
    let started = ok(&user, "run_scenarios", json!({ "path": "line.json", "names": ["Without breakdowns"] }));
    let run = started["runs"][0]["run"].clone();
    user.wait_for_runs();
    let decisions = || ok(&user, "get_decisions", json!({ "run": run, "object": "Work", "to": "1min" }));
    let scenario = || ok(&user, "get_status", json!({ "path": "line.json", "full": true }))["scenarios"][0].clone();
    let as_it_ran = decisions();
    assert_eq!(scenario()["current"], true);

    // A draft just made is the version the check used.
    grant_draft(&place, &user);
    assert_eq!(scenario()["current"], true, "{}", scenario());
    assert_eq!(scenario()["run"], run);

    // Changed, the model would run otherwise, and the run again goes as it went.
    let mut draft = conveyors();
    draft["classes"][0]["attributes"]["process_time"] = json!("00:00:09");
    place.folder.write("libraries/conveyors/drafts/line/library.json", &draft.to_string());
    assert_eq!(scenario()["current"], false, "{}", scenario());
    assert_eq!(decisions(), as_it_ran);
}
