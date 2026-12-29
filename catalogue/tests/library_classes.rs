//! The class operations on the model's draft of a library (ADR 0040, spec issue 353, PR E6):
//! `library` on the seven class operations changes the draft, which an agent needs the grant for;
//! a class renamed, moved or removed in the draft carries into the model, as one step of its
//! history that undo puts back in both files; a removal is refused while the model uses the class;
//! and a class another library builds on stays as it is.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

struct Place {
    folder: TempFolder,
    home: TempFolder,
}

const DRAFT: &str = "libraries/conveyors/drafts/line/library.json";
const MOVES: &str = "libraries/conveyors/drafts/line/moves.json";

impl Place {
    /// A models folder whose `line.json` uses conveyors 1, installed in crabsim's home, with an
    /// instance of `conveyors/Belt` and a class of its own deriving from it.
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

    fn draft(&self) -> Value {
        serde_json::from_str(&self.folder.read(DRAFT)).unwrap()
    }

    /// The classes the draft moved since its version, which its `library.json` can't hold.
    fn moves(&self) -> Value {
        serde_json::from_str(&self.folder.read(MOVES)).unwrap()
    }

    fn model(&self) -> Value {
        serde_json::from_str(&self.folder.read("line.json")).unwrap()
    }

    /// An agent holding `line.json`'s claim with the grant for conveyors.
    fn granted_agent(&self) -> Catalogue {
        let agent = self.open(Source::Mcp);
        ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "tidy the belts", "doing": "editing conveyors" }));
        ok(&agent, "add_request", json!({ "path": "line.json", "reason": "the belts need tidying", "grant": "conveyors" }));
        ok(&self.open(Source::Cli), "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
        ok(&agent, "read_model", json!({ "path": "line.json" }));
        agent
    }
}

fn conveyors() -> Value {
    json!({
        "format_version": 1, "name": "conveyors", "version": 1,
        "classes": [
            { "name": "Belt", "parent": "Station", "attributes": { "process_time": "00:00:04" } },
            { "name": "Fast belt", "parent": "Belt", "attributes": { "process_time": "00:00:02" } }
        ]
    })
}

const LINE: &str = r#"{"format_version":3,"libraries":{"conveyors":1},
  "classes":[{"name":"My belt","parent":"conveyors/Belt"}],
  "instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"conveyors/Belt","position":{"x":3,"y":0}},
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

fn names(list: &Value) -> Vec<&str> {
    list.as_array().into_iter().flatten().filter_map(|item| item["name"].as_str()).collect()
}

#[test]
fn a_library_s_class_changes_in_the_model_s_draft_only_with_the_grant() {
    let place = Place::new("draft-grant");
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "looking" }));

    // A published version doesn't change: the model's own classes are its to change, and the
    // refusal says where a library's class changes.
    let published = refused(&agent, "set_class_values", json!({ "path": "line.json", "values": [{ "name": "conveyors/Belt", "attribute": "process_time", "value": "00:00:03" }] }));
    assert!(message(&published).contains("give `library` `conveyors` and its path there, `Belt`"), "{published}");

    // Without the grant, the draft is refused, naming the request that asks for it, and none is made.
    let ungranted = refused(&agent, "set_class_values", json!({ "path": "line.json", "library": "conveyors", "values": [{ "name": "Belt", "attribute": "process_time", "value": "00:00:03" }] }));
    assert_eq!(ungranted["kind"], "not_editor", "{ungranted}");
    assert!(message(&ungranted).contains("add_request's `grant`"), "{ungranted}");
    assert!(!place.folder.join(DRAFT).exists());
    ok(&agent, "release_model", json!({ "path": "line.json" }));

    // The user needs none: the draft is made from the version the model uses.
    let user = place.open(Source::Cli);
    let unused = refused(&user, "add_folder", json!({ "path": "line.json", "library": "robots", "folder": "Cells" }));
    assert!(message(&unused).contains("uses no library `robots`"), "{unused}");
    let set = ok(&user, "set_class_values", json!({ "path": "line.json", "library": "conveyors", "values": [{ "name": "Belt", "attribute": "process_time", "value": "00:00:03" }] }));
    assert_eq!(set["valid"], true, "{set}");
    assert_eq!(place.draft()["classes"][0]["attributes"]["process_time"], "00:00:03");
    let resolved = ok(&user, "get_attributes", json!({ "path": "line.json", "target": { "instance": "Work" } }));
    assert_eq!(resolved["attributes"][0], json!({ "attribute": "process_time", "type": "Time", "given_by": ["lines", "table", "function"], "value": "00:00:03", "from": "class", "class": "conveyors/Belt" }), "{resolved}");
    // The version itself stays as it was.
    let version: Value = serde_json::from_str(&place.home.read("libraries/conveyors/v1/library.json")).unwrap();
    assert_eq!(version["classes"][0]["attributes"]["process_time"], "00:00:04");
}

#[test]
fn a_class_renamed_in_the_draft_is_renamed_in_the_model_and_undo_puts_both_back() {
    let place = Place::new("draft-rename");
    let agent = place.granted_agent();
    let model_before = place.folder.read("line.json");

    let renamed = ok(&agent, "rename_class", json!({ "path": "line.json", "library": "conveyors", "name": "Belt", "to": "Slow belt" }));
    assert_eq!(renamed["valid"], true, "{renamed}");
    let draft = place.draft();
    assert_eq!(names(&draft["classes"]), ["Slow belt", "Fast belt"], "{draft}");
    assert_eq!(draft["classes"][1]["parent"], "Slow belt", "{draft}");
    // The draft records the move, so a model upgrading to the version it becomes follows it.
    assert_eq!(place.moves(), json!([{ "from": "Belt", "to": "Slow belt" }]));
    let model = place.model();
    assert_eq!(model["instances"][1]["class"], "conveyors/Slow belt", "{model}");
    assert_eq!(model["classes"][0]["parent"], "conveyors/Slow belt", "{model}");

    // A move into a folder is a rename too; renamed again, the move keeps its first path.
    ok(&agent, "add_folder", json!({ "path": "line.json", "library": "conveyors", "folder": "Lines" }));
    ok(&agent, "move_to_folder", json!({ "path": "line.json", "library": "conveyors", "names": ["Slow belt"], "folder": "Lines" }));
    assert_eq!(place.moves(), json!([{ "from": "Belt", "to": "Lines/Slow belt" }]));
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Lines/Slow belt");

    // Each step is one in the model's history, undone in both files: the folder's move, the
    // folder, then the rename.
    let history = ok(&agent, "get_history", json!({ "path": "line.json" }));
    assert_eq!(history["entries"][0]["what"], "move Slow belt into Lines in library conveyors", "{history}");
    ok(&agent, "undo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(names(&place.draft()["classes"]), ["Slow belt", "Fast belt"]);
    assert!(place.draft().get("folders").is_none(), "{}", place.draft());
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Slow belt");
    ok(&agent, "undo_model", json!({ "path": "line.json" }));
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt"]);
    assert!(!place.folder.join(MOVES).exists());
    assert_eq!(place.folder.read("line.json"), model_before);
    // Redone, both come back.
    ok(&agent, "redo_model", json!({ "path": "line.json" }));
    assert_eq!(names(&place.draft()["classes"]), ["Slow belt", "Fast belt"]);
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Slow belt");
    ok(&agent, "validate_model", json!({ "path": "line.json" }));
}

#[test]
fn a_change_only_to_the_draft_is_a_step_of_the_model_s_history_too() {
    let place = Place::new("draft-only");
    let agent = place.granted_agent();
    let model_before = place.folder.read("line.json");
    let added = ok(&agent, "add_classes", json!({ "path": "line.json", "library": "conveyors", "classes": [{ "name": "Roller", "parent": "Station" }, { "name": "Long roller", "parent": "Roller", "attributes": { "capacity": 3 } }] }));
    assert_eq!(added["changed"], 2, "{added}");
    ok(&agent, "set_parent", json!({ "path": "line.json", "library": "conveyors", "classes": [{ "name": "Long roller", "parent": "Belt" }] }));
    assert_eq!(place.draft()["classes"][3]["parent"], "Belt");
    assert_eq!(place.folder.read("line.json"), model_before);
    ok(&agent, "undo_model", json!({ "path": "line.json" }));
    assert_eq!(place.draft()["classes"][3]["parent"], "Roller");
    ok(&agent, "undo_model", json!({ "path": "line.json" }));
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt"]);

    // A library sets no values on a built-in class, and copies only its own classes.
    let built_in = refused(&agent, "set_class_values", json!({ "path": "line.json", "library": "conveyors", "values": [{ "name": "Station", "attribute": "capacity", "value": 2 }] }));
    assert!(message(&built_in).contains("on which a library sets no values"), "{built_in}");
    let copied = ok(&agent, "add_classes", json!({ "path": "line.json", "library": "conveyors", "classes": [{ "name": "Belt 2", "copy_of": "Belt" }] }));
    assert_eq!(copied["valid"], true, "{copied}");
    assert_eq!(place.draft()["classes"][2]["attributes"]["process_time"], "00:00:04");
    // The chat words a call as the history does.
    let words = crabsim_catalogue::word_call("add_folder", &json!({ "path": "line.json", "library": "conveyors", "folder": "Lines" })).unwrap();
    assert_eq!(words, ["add the folder Lines in library conveyors"]);
}

#[test]
fn removing_a_class_from_the_draft_is_refused_while_the_model_uses_it() {
    let place = Place::new("draft-remove");
    let agent = place.granted_agent();
    let draft_before = place.folder.read(DRAFT);

    // The draft's own classes deriving from it, then the model's instances and classes.
    let derived = refused(&agent, "remove_classes", json!({ "path": "line.json", "library": "conveyors", "names": ["Belt"] }));
    assert!(message(&derived).contains("the classes `Fast belt` derive from it"), "{derived}");
    ok(&agent, "remove_classes", json!({ "path": "line.json", "library": "conveyors", "names": ["Fast belt"] }));
    let used = refused(&agent, "remove_classes", json!({ "path": "line.json", "library": "conveyors", "names": ["Belt"] }));
    assert!(message(&used).contains("the model uses `conveyors/Belt`"), "{used}");
    assert!(message(&used).contains("the classes `My belt` derive from it"), "{used}");
    assert!(message(&used).contains("the instances `Work`"), "{used}");
    assert_eq!(names(&place.draft()["classes"]), ["Belt"]);

    // With delete_dependents, what depends on it in both files goes with it, as one step.
    let removed = ok(&agent, "remove_classes", json!({ "path": "line.json", "library": "conveyors", "names": ["Belt"], "delete_dependents": true }));
    assert_eq!(removed["also_removed"]["instances"], json!(["Work"]), "{removed}");
    assert_eq!(removed["also_removed"]["classes"], json!(["My belt"]), "{removed}");
    assert!(names(&place.draft()["classes"]).is_empty(), "{}", place.draft());
    assert_eq!(names(&place.model()["instances"]), ["In", "Out"]);
    ok(&agent, "undo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(place.folder.read(DRAFT), draft_before);
    assert_eq!(names(&place.model()["instances"]), ["In", "Work", "Out"]);
}

#[test]
fn a_class_another_used_library_builds_on_stays_as_it_is() {
    let place = Place::new("draft-built-on");
    place.home.write(
        "libraries/robots/v1/library.json",
        &json!({ "format_version": 1, "name": "robots", "version": 1, "libraries": { "conveyors": 1 }, "classes": [{ "name": "Cell", "parent": "conveyors/Belt" }] }).to_string(),
    );
    let user = place.open(Source::Cli);
    let text = LINE.replace(r#""libraries":{"conveyors":1}"#, r#""libraries":{"conveyors":1,"robots":1}"#);
    ok(&user, "write_model", json!({ "path": "line.json", "text": text, "overwrite": true }));
    let refusal = refused(&user, "rename_class", json!({ "path": "line.json", "library": "conveyors", "name": "Belt", "to": "Slow belt" }));
    assert!(message(&refusal).contains("`robots/Cell` of library `robots` derives from `conveyors/Belt`"), "{refusal}");
    assert!(message(&refusal).ends_with("Nothing was changed"), "{refusal}");
    // The draft made for the refused call goes again.
    assert!(!place.folder.join(DRAFT).exists());
    // A class of a library the draft builds on is that library's, in the draft too.
    let read_only = refused(&user, "set_class_values", json!({ "path": "line.json", "library": "robots", "values": [{ "name": "conveyors/Belt", "attribute": "capacity", "value": 2 }] }));
    assert!(message(&read_only).contains("which this library builds on and can't change"), "{read_only}");
}

#[test]
fn a_published_draft_keeps_the_moves_it_recorded() {
    let place = Place::new("draft-moves");
    let agent = place.granted_agent();
    ok(&agent, "rename_class", json!({ "path": "line.json", "library": "conveyors", "name": "Belt", "to": "Slow belt" }));
    ok(&agent, "add_request", json!({ "path": "line.json", "reason": "other lines want the name", "publish": { "library": "conveyors" } }));
    let answered = ok(&place.open(Source::Cli), "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
    assert_eq!(answered["published"]["version"], 2, "{answered}");
    let version: Value = serde_json::from_str(&place.home.read("libraries/conveyors/v2/library.json")).unwrap();
    assert_eq!(version["moves"], json!([{ "from": "Belt", "to": "Slow belt" }]), "{version}");
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Slow belt");
}

/// A model using `cells`, whose table classes name MU classes of `cells` in their cells: one has its
/// columns from `base`, which `cells` builds on, the other gives an instance an attribute that is a table.
fn with_tables(name: &str, libraries: Value) -> Place {
    let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
    let columns = json!([{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }]);
    for version in [1, 2] {
        let base = json!({ "format_version": 1, "name": "base", "version": version, "classes": [{ "name": "Times", "parent": "Table", "attributes": { "columns": columns } }] });
        place.home.write(&format!("libraries/base/v{version}/library.json"), &base.to_string());
    }
    let cells = json!({
        "format_version": 1, "name": "cells", "version": 1, "libraries": { "base": 1 },
        "classes": [
            { "name": "Lines/Press", "parent": "Station", "attributes": { "own_attributes": { "mine": { "type": "Table", "columns": columns } } } },
            { "name": "Lines/Frame", "parent": "MU" },
            { "name": "Cell times", "parent": "base/Times", "attributes": { "rows": [["Lines/Frame", "00:00:30"]] } }
        ]
    });
    place.home.write("libraries/cells/v1/library.json", &cells.to_string());
    let line = json!({
        "format_version": 5, "libraries": libraries,
        "instances": [{ "name": "Press", "class": "cells/Lines/Press", "attributes": { "mine": [["cells/Lines/Frame", "00:00:20"]] } }, { "name": "Times", "class": "cells/Cell times" }],
        "connections": []
    });
    place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": line.to_string() })).unwrap();
    place
}

#[test]
fn renaming_in_a_draft_reaches_the_cells_of_tables_in_it_and_in_the_model() {
    // As the library pins the one it builds on, with that version kept beside another, and with another in its place.
    let uses = [json!({ "cells": 1 }), json!({ "base": { "version": 2, "kept": [1] }, "cells": 1 }), json!({ "base": 2, "cells": { "version": 1, "uses": { "base": 2 } } })];
    for (n, libraries) in uses.into_iter().enumerate() {
        let place = with_tables(&format!("draft-tables-{n}"), libraries.clone());
        let user = place.open(Source::Cli);
        let rename = |from: &str, to: &str| {
            ok(&user, "rename_class", json!({ "path": "line.json", "library": "cells", "name": from, "to": to }));
            let draft: Value = serde_json::from_str(&place.folder.read("libraries/cells/drafts/line/library.json")).unwrap();
            let model: Value = serde_json::from_str(&place.folder.read("line.json")).unwrap();
            let times = draft["classes"].as_array().unwrap().iter().find(|class| class["name"] == "Cell times").unwrap();
            (times["attributes"]["rows"][0][0].clone(), model["instances"][0]["attributes"]["mine"][0][0].clone())
        };
        // A folder, so the class whose attribute it is moves with the class its cells name.
        assert_eq!(rename("Lines", "Halls"), (json!("Halls/Frame"), json!("cells/Halls/Frame")), "{libraries}");
        assert_eq!(rename("Halls/Frame", "Halls/Door"), (json!("Halls/Door"), json!("cells/Halls/Door")), "{libraries}");
        let validated = ok(&user, "validate_model", json!({ "path": "line.json" }));
        assert_eq!(validated["valid"], true, "{validated}");
    }
}

// --- Throwing a draft away and publishing an overtaken one (issue 380) ---

const DRAFT_FOLDER: &str = "libraries/conveyors/drafts/line";

/// The class operations on the draft, as the user.
fn in_draft(user: &Catalogue, name: &str, mut input: Value) -> Value {
    input["path"] = json!("line.json");
    input["library"] = json!("conveyors");
    ok(user, name, input)
}

fn discard(user: &Catalogue) -> Value {
    ok(user, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }))
}

#[test]
fn a_draft_thrown_away_takes_the_model_back_to_the_version_and_undo_brings_it_back() {
    let place = Place::new("discard");
    let user = place.open(Source::Cli);
    let none = refused(&user, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    assert!(message(&none).contains("no draft of library `conveyors`"), "{none}");

    ok(&user, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": "// speeds\n", "library": "conveyors" }));
    in_draft(&user, "rename_class", json!({ "name": "Belt", "to": "Lines/Slow belt" }));
    in_draft(&user, "set_class_values", json!({ "values": [{ "name": "Lines/Slow belt", "attribute": "process_time", "value": "00:00:09" }] }));
    // Called what the renamed one was: it is told apart from it.
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Belt", "parent": "Station" }] }));
    place.folder.write(&format!("{DRAFT_FOLDER}/conveyors.wasm"), "built");
    let (draft, moves, renamed) = (place.folder.read(DRAFT), place.folder.read(MOVES), place.model());
    assert_eq!(renamed["instances"][1]["class"], "conveyors/Lines/Slow belt");

    let discarded = discard(&user);
    assert_eq!((&discarded["library"], &discarded["version"]), (&json!("conveyors"), &json!(1)), "{discarded}");
    assert!(!place.folder.join("libraries/conveyors/drafts").exists());
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Belt");
    assert_eq!(place.model()["classes"][0]["parent"], "conveyors/Belt");
    assert_eq!(ok(&user, "validate_model", json!({ "path": "line.json" }))["valid"], true);
    let resolved = ok(&user, "get_attributes", json!({ "path": "line.json", "target": { "instance": "Work" } }));
    assert_eq!(resolved["attributes"][0]["value"], "00:00:04", "the version's own: {resolved}");
    let history = ok(&user, "get_history", json!({ "path": "line.json" }));
    assert_eq!(history["entries"][0]["what"], "throw away the draft of library conveyors", "{history}");

    // One undo brings back the very draft, its code and built module with it, and redo takes it again.
    let whole = |there: bool| {
        assert_eq!(place.folder.join(DRAFT_FOLDER).exists(), there);
        if there {
            assert_eq!((place.folder.read(DRAFT), place.folder.read(MOVES)), (draft.clone(), moves.clone()));
            assert_eq!(place.folder.read(&format!("{DRAFT_FOLDER}/conveyors/src/lib.rs")), "// speeds\n");
            assert_eq!(place.folder.read(&format!("{DRAFT_FOLDER}/conveyors.wasm")), "built");
            assert_eq!(place.model(), renamed);
        } else {
            assert_eq!(place.model()["instances"][1]["class"], "conveyors/Belt");
        }
    };
    for _ in 0..2 {
        ok(&user, "undo_model", json!({ "path": "line.json" }));
        whole(true);
        ok(&user, "redo_model", json!({ "path": "line.json" }));
        whole(false);
    }
    // Several steps at once go past it, and its code changes as crabsim's own.
    ok(&user, "undo_model", json!({ "path": "line.json", "steps": 3 }));
    assert_eq!(names(&place.draft()["classes"]), ["Lines/Slow belt", "Fast belt"]);
    assert_eq!(place.draft()["classes"][0]["attributes"]["process_time"], "00:00:04");
    ok(&user, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": "// other\n", "library": "conveyors" }));
}

#[test]
fn a_draft_begun_again_after_one_was_thrown_away_undoes_past_both() {
    let place = Place::new("discard-again");
    let user = place.open(Source::Cli);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "First", "parent": "Station" }] }));
    discard(&user);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Second", "parent": "Station" }] }));
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "Second"]);
    discard(&user);
    let undo = || ok(&user, "undo_model", json!({ "path": "line.json" }));
    undo();
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "Second"]);
    undo();
    assert!(!place.folder.join(DRAFT).exists());
    undo();
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "First"]);
    ok(&user, "redo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "Second"]);
}

#[test]
fn a_draft_stays_while_the_model_uses_what_only_it_has() {
    let place = Place::new("discard-used");
    let user = place.open(Source::Cli);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }, { "name": "Tote", "parent": "MU" }] }));
    let try_it = || refused(&user, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    let kept = |refusal: &Value, words: &str| {
        assert!(message(refusal).contains(words), "{refusal}");
        assert!(place.folder.join(DRAFT).is_file());
        assert!(!place.folder.join(".crabsim/discarded-drafts").exists());
    };
    // An instance of a class added there.
    ok(&user, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Roller" }] }));
    let refusal = try_it();
    kept(&refusal, "the instances `Work` are of it");
    assert!(!message(&refusal).contains("delete_dependents"), "{refusal}");
    ok(&user, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Belt" }] }));
    // A line naming one.
    ok(&user, "add_expectations", json!({ "path": "line.json", "expectations": [{ "id": "totes", "text": "Work.entering_mu.class in conveyors/Tote", "scenarios": ["With breakdowns"] }] }));
    kept(&try_it(), "`conveyors/Tote`");
    ok(&user, "remove_expectations", json!({ "path": "line.json", "ids": ["totes"] }));
    discard(&user);
    assert!(!place.folder.join(DRAFT).exists());
}

#[test]
fn a_draft_that_cant_be_read_is_thrown_away_too() {
    let place = Place::new("discard-broken");
    let user = place.open(Source::Cli);
    in_draft(&user, "rename_class", json!({ "name": "Belt", "to": "Slow belt" }));
    place.folder.write(DRAFT, "{ broken");
    assert_eq!(ok(&user, "validate_model", json!({ "path": "line.json" }))["valid"], false);
    discard(&user);
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Belt");
    assert_eq!(ok(&user, "validate_model", json!({ "path": "line.json" }))["valid"], true);
}

#[test]
fn an_agent_only_asks_for_a_draft_to_be_thrown_away() {
    let place = Place::new("discard-asked");
    let agent = place.granted_agent();
    let user = place.open(Source::Cli);
    let direct = refused(&agent, "discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    assert!(message(&direct).contains("only for the user"), "{direct}");

    // Asked while the model couldn't do without the draft, it is refused at once.
    ok(&agent, "add_classes", json!({ "path": "line.json", "library": "conveyors", "classes": [{ "name": "Roller", "parent": "Station" }] }));
    ok(&agent, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Roller" }] }));
    let ask = json!({ "path": "line.json", "reason": "the belts were fast enough", "discard_library_draft": "conveyors" });
    assert!(message(&refused(&agent, "add_request", ask.clone())).contains("`Work`"));
    ok(&agent, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Belt" }] }));
    let unknown = refused(&agent, "add_request", json!({ "path": "line.json", "reason": "x", "discard_library_draft": "robots" }));
    assert!(message(&unknown).contains("no draft of library `robots`"), "{unknown}");
    let users = refused(&user, "add_request", json!({ "path": "line.json", "words": "x", "discard_library_draft": "conveyors" }));
    assert!(!message(&users).is_empty(), "{users}");
    ok(&agent, "add_request", ask);
    let status = ok(&user, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][1]["discard_library_draft"], json!({ "library": "conveyors" }), "{status}");

    // Made to need it since, the request stays waiting and the draft stays.
    ok(&agent, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Roller" }] }));
    let accept = json!({ "path": "line.json", "request": "r2", "answer": "accept" });
    let before = place.folder.read("line.json");
    let stays = refused(&user, "answer_request", accept.clone());
    assert!(message(&stays).ends_with("The request stays waiting"), "{stays}");
    assert_eq!(place.folder.read("line.json"), before);
    assert!(place.folder.join(DRAFT).is_file());
    ok(&agent, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Belt" }] }));

    let answered = ok(&user, "answer_request", accept);
    assert_eq!((&answered["state"], &answered["draft_discarded"]), (&json!("accepted"), &json!("conveyors")), "{answered}");
    assert!(!place.folder.join(DRAFT).exists());
    // A change the agent reads before its next.
    let unread = refused(&agent, "set_model_description", json!({ "path": "line.json", "description": "x" }));
    assert!(message(&unread).contains("changed since your last change or read"), "{unread}");
    // Undone, the draft is back and the request waits again.
    ok(&user, "take_model", json!({ "path": "line.json" }));
    ok(&user, "undo_model", json!({ "path": "line.json" }));
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "Roller"]);
    assert!(place.model()["requests"][1].get("state").is_none(), "{}", place.model());
}

#[test]
fn a_check_on_a_draft_doesnt_stand_for_the_model_without_it() {
    let place = Place::new("discard-check");
    let user = place.open(Source::Cli);
    ok(&user, "add_expectations", json!({ "path": "line.json", "expectations": [{ "id": "busy", "text": "Work.working_share since start >= 10%", "scenarios": ["With breakdowns"] }] }));
    in_draft(&user, "set_class_values", json!({ "values": [{ "name": "Belt", "attribute": "process_time", "value": "00:00:05" }] }));
    ok(&user, "run_scenarios", json!({ "path": "line.json", "names": ["With breakdowns"] }));
    user.wait_for_runs();
    let current = || {
        let status = ok(&user, "get_status", json!({ "path": "line.json", "full": true }));
        status["scenarios"].as_array().unwrap().iter().find(|scenario| scenario["name"] == "With breakdowns").unwrap()["current"].clone()
    };
    assert_eq!(current(), true);
    discard(&user);
    assert_eq!(current(), false);
}

#[test]
fn a_deleted_model_takes_its_drafts_along_and_leaves_another_models() {
    let place = Place::new("discard-deleted");
    let user = place.open(Source::Cli);
    ok(&user, "copy_model", json!({ "from": "line.json", "to": "line/night.json" }));
    for path in ["line.json", "line/night.json"] {
        ok(&user, "add_classes", json!({ "path": path, "library": "conveyors", "classes": [{ "name": "Roller", "parent": "Station" }] }));
    }
    let night = "libraries/conveyors/drafts/line/night/library.json";
    let deleted = ok(&user, "delete_model", json!({ "path": "line.json" }));
    assert_eq!(deleted["drafts"], json!(["conveyors"]), "{deleted}");
    assert!(!place.folder.join(DRAFT).exists());
    assert!(place.folder.join(night).is_file(), "the draft of a model in the folder `line` is its own");
    // Written anew, the model starts from the version.
    ok(&user, "write_model", json!({ "path": "line.json", "text": LINE }));
    let library = ok(&user, "get_library", json!({ "path": "line.json", "library": "conveyors" }));
    assert!(library.get("draft").is_none(), "{library}");
}

/// Conveyors 2, in which `classes` moved, from its first path to its second.
fn moved(place: &Place, version: u32, classes: Value, moves: &[(&str, &str)]) {
    let moves: Vec<Value> = moves.iter().map(|(from, to)| json!({ "from": from, "to": to })).collect();
    let library = json!({ "format_version": 1, "name": "conveyors", "version": version, "classes": classes, "moves": moves });
    place.home.write(&format!("libraries/conveyors/v{version}/library.json"), &library.to_string());
}

/// Publishes the draft by the user's own request, as the window does.
fn publish(user: &Catalogue) -> Result<Value, Value> {
    ok(user, "add_request", json!({ "path": "line.json", "words": "publish it", "publish": { "library": "conveyors" } }));
    let requests = ok(user, "get_status", json!({ "path": "line.json", "full": true }))["requests"].as_array().unwrap().clone();
    let request = requests.last().unwrap()["id"].clone();
    common::call(user, "answer_request", json!({ "path": "line.json", "request": request, "answer": "accept" })).map_err(|error| error.to_json())
}

fn published(place: &Place, version: u32) -> Value {
    serde_json::from_str(&place.home.read(&format!("libraries/conveyors/v{version}/library.json"))).unwrap()
}

#[test]
fn publishing_an_overtaken_draft_takes_over_the_classes_a_newer_version_moved() {
    let place = Place::new("overtaken");
    let user = place.open(Source::Cli);
    in_draft(&user, "set_class_values", json!({ "values": [{ "name": "Belt", "attribute": "process_time", "value": "00:00:07" }] }));
    in_draft(&user, "rename_class", json!({ "name": "Fast belt", "to": "Quick belt" }));
    // Meanwhile versions 2 and 3 moved both classes, Belt twice.
    moved(&place, 2, json!([{ "name": "Lines/Belt", "parent": "Station" }, { "name": "Lines/Fast belt", "parent": "Lines/Belt" }]), &[("Belt", "Lines/Belt"), ("Fast belt", "Lines/Fast belt")]);
    moved(&place, 3, json!([{ "name": "Lines/Main belt", "parent": "Station" }, { "name": "Lines/Fast belt", "parent": "Lines/Main belt" }]), &[("Lines/Belt", "Lines/Main belt")]);
    // Models on every version before.
    for version in 1..=3 {
        let text = LINE.replace(r#""conveyors":1"#, &format!(r#""conveyors":{version}"#)).replace("conveyors/Belt", ["conveyors/Belt", "conveyors/Lines/Belt", "conveyors/Lines/Main belt"][version - 1]);
        ok(&user, "write_model", json!({ "path": format!("on-{version}.json"), "text": text }));
    }

    let answered = publish(&user).unwrap();
    assert_eq!(answered["published"]["moved"], json!([{ "from": "Belt", "to": "Lines/Main belt" }]), "{answered}");
    // Belt is where version 3 has it, with the draft's values; the one the draft renamed is where
    // the draft has it, and its parent follows.
    let library = published(&place, 4);
    assert_eq!(library["classes"][0], json!({ "name": "Lines/Main belt", "parent": "Station", "attributes": { "process_time": "00:00:07" } }), "{library}");
    assert_eq!((&library["classes"][1]["name"], &library["classes"][1]["parent"]), (&json!("Quick belt"), &json!("Lines/Main belt")), "{library}");
    assert_eq!(library["moves"], json!([{ "from": "Lines/Fast belt", "to": "Quick belt" }]), "{library}");
    let model = place.model();
    assert_eq!(model["libraries"], json!({ "conveyors": 4 }), "{model}");
    assert_eq!((&model["instances"][1]["class"], &model["classes"][0]["parent"]), (&json!("conveyors/Lines/Main belt"), &json!("conveyors/Lines/Main belt")), "{model}");
    assert_eq!(ok(&user, "validate_model", json!({ "path": "line.json" }))["valid"], true);
    assert!(!place.folder.join(DRAFT).exists());

    // Every other model follows, whichever version it is on.
    for version in 1..=3 {
        let path = format!("on-{version}.json");
        ok(&user, "use_library", json!({ "path": path, "library": "conveyors", "version": 4 }));
        let model: Value = serde_json::from_str(&place.folder.read(&path)).unwrap();
        assert_eq!(model["instances"][1]["class"], "conveyors/Lines/Main belt", "{path}: {model}");
    }
}

#[test]
fn an_overtaken_draft_with_another_class_where_one_moved_to_says_what_to_rename() {
    let place = Place::new("overtaken-taken");
    let user = place.open(Source::Cli);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Lines/Belt", "parent": "Station" }] }));
    moved(&place, 2, json!([{ "name": "Lines/Belt", "parent": "Station" }, { "name": "Fast belt", "parent": "Lines/Belt" }]), &[("Belt", "Lines/Belt")]);
    let refusal = publish(&user).unwrap_err();
    assert!(message(&refusal).contains("version 2 moved `Belt` to `Lines/Belt`, and the draft has another class called `Lines/Belt`"), "{refusal}");
    assert!(message(&refusal).ends_with("The request stays waiting"), "{refusal}");
    assert!(place.folder.join(DRAFT).is_file());
    assert!(!place.home.join("libraries/conveyors/v3").exists());

    // Renamed, it publishes.
    in_draft(&user, "rename_class", json!({ "name": "Lines/Belt", "to": "Lines/Other belt" }));
    ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(names(&published(&place, 3)["classes"]), ["Lines/Belt", "Fast belt", "Lines/Other belt"]);
    assert_eq!(place.model()["instances"][1]["class"], "conveyors/Lines/Belt");
}

// --- Undo across a published draft, and drafts beside other libraries ---

fn undo(user: &Catalogue) -> Value {
    ok(user, "undo_model", json!({ "path": "line.json" }))
}

/// Whether the model has no problems but that no Rust is installed to build the draft's code.
fn valid(user: &Catalogue) -> bool {
    let found = ok(user, "validate_model", json!({ "path": "line.json" }));
    let problems: Vec<&str> = found["problems"].as_array().unwrap().iter().filter_map(|problem| problem["message"].as_str()).filter(|message| !message.contains("built")).collect();
    println!("{problems:?}");
    problems.is_empty()
}

fn with_robots(place: &Place) {
    let robots = json!({ "format_version": 1, "name": "robots", "version": 1, "classes": [{ "name": "Cell", "parent": "Station" }] });
    place.home.write("libraries/robots/v1/library.json", &robots.to_string());
}

#[test]
fn undoing_the_publishing_of_a_draft_brings_the_draft_back() {
    let place = Place::new("undo-publish");
    let user = place.open(Source::Cli);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }] }));
    in_draft(&user, "rename_class", json!({ "name": "Belt", "to": "Slow belt" }));
    ok(&user, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": "// speeds\n", "library": "conveyors" }));
    ok(&user, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Roller" }] }));
    let (draft, moves) = (place.folder.read(DRAFT), place.folder.read(MOVES));
    publish(&user).unwrap();
    let after = place.folder.read("line.json");
    assert!(!place.folder.join("libraries/conveyors/drafts").exists());

    for _ in 0..2 {
        undo(&user);
        assert!(valid(&user));
        assert_eq!((place.folder.read(DRAFT), place.folder.read(MOVES)), (draft.clone(), moves.clone()));
        assert_eq!(place.folder.read(&format!("{DRAFT_FOLDER}/conveyors/src/lib.rs")), "// speeds\n");
        assert_eq!(place.model()["libraries"], json!({ "conveyors": 1 }));
        ok(&user, "redo_model", json!({ "path": "line.json" }));
        assert!(valid(&user));
        assert_eq!(place.folder.read("line.json"), after);
        assert!(!place.folder.join(DRAFT).exists());
    }

    // A draft made again after it goes with its step, and the undo goes on past the publishing: the
    // answer, the request, the class, the code module, the rename and the new class.
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Second", "parent": "Station" }] }));
    undo(&user);
    assert!(!place.folder.join(DRAFT).exists());
    for _ in 0..6 {
        undo(&user);
        assert!(valid(&user));
    }
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt"]);
    assert!(place.draft().get("code").is_none(), "{}", place.draft());
    // Published again, the versions there already stay.
    ok(&user, "redo_model", json!({ "path": "line.json", "steps": 4 }));
    assert_eq!(publish(&user).unwrap()["published"]["version"], 3);
}

#[test]
fn a_draft_made_by_its_code_or_a_grant_after_one_was_published_undoes_past_it() {
    for by_grant in [false, true] {
        let place = Place::new(if by_grant { "undo-grant" } else { "undo-code" });
        let user = place.open(Source::Cli);
        in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }] }));
        publish(&user).unwrap();
        if by_grant {
            let agent = place.open(Source::Mcp);
            ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
            ok(&agent, "add_request", json!({ "path": "line.json", "reason": "x", "grant": "conveyors" }));
            ok(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" }));
            ok(&user, "take_model", json!({ "path": "line.json" }));
        } else {
            ok(&user, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": "// a\n", "library": "conveyors" }));
        }
        assert_eq!(place.draft()["version"], 2);
        for _ in 0..10 {
            if place.folder.join(DRAFT).exists() && place.draft()["version"] == 1 {
                break;
            }
            undo(&user);
            assert!(valid(&user));
        }
        assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt", "Roller"]);
    }
}

#[test]
fn an_undo_that_cant_finish_leaves_the_model_as_it_was() {
    let place = Place::new("undo-half");
    let user = place.open(Source::Cli);
    in_draft(&user, "rename_class", json!({ "name": "Belt", "to": "Slow belt" }));
    discard(&user);
    std::fs::remove_dir_all(place.folder.join(".crabsim/discarded-drafts")).unwrap();
    let before = place.folder.read("line.json");
    let refusal = refused(&user, "undo_model", json!({ "path": "line.json" }));
    assert!(message(&refusal).contains("can't be brought back") && message(&refusal).ends_with("Nothing was undone"), "{refusal}");
    assert_eq!(place.folder.read("line.json"), before);
    assert!(!place.folder.join("libraries/conveyors/drafts").exists());
    // The history still ends at the file, so work goes on.
    ok(&user, "set_model_description", json!({ "path": "line.json", "description": "x" }));
    undo(&user);
    assert_eq!(place.folder.read("line.json"), before);
}

#[test]
fn the_first_code_of_a_draft_is_a_step_and_the_steps_before_it_undo() {
    let place = Place::new("undo-first-code");
    let user = place.open(Source::Cli);
    in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }] }));
    let write = |text: &str| ok(&user, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": text, "library": "conveyors" }));
    write("// one\n");
    write("// two\n");
    let history = ok(&user, "get_history", json!({ "path": "line.json" }));
    assert_eq!(history["entries"].as_array().unwrap().len(), 2, "only the module's first file: {history}");
    assert_eq!(history["entries"][0]["what"], "add the code module of library conveyors", "{history}");
    undo(&user);
    assert!(place.draft().get("code").is_none());
    undo(&user);
    assert_eq!(names(&place.draft()["classes"]), ["Belt", "Fast belt"]);
    ok(&user, "redo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(place.draft()["code"], json!(["conveyors"]));
    // Undone and written again, the library lists it again.
    undo(&user);
    write("// three\n");
    assert_eq!(place.draft()["code"], json!(["conveyors"]));
}

#[test]
fn a_model_on_a_draft_uses_another_library() {
    for by_request in [false, true] {
        let place = Place::new(if by_request { "use-asked" } else { "use-beside" });
        with_robots(&place);
        let user = place.open(Source::Cli);
        in_draft(&user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }] }));
        ok(&user, "change_class", json!({ "path": "line.json", "instances": [{ "name": "Work", "class": "conveyors/Roller" }] }));
        if by_request {
            ok(&user, "add_request", json!({ "path": "line.json", "words": "x", "use_library": { "library": "robots", "version": 1 } }));
            ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
        } else {
            ok(&user, "use_library", json!({ "path": "line.json", "library": "robots", "version": 1 }));
        }
        assert_eq!(place.model()["libraries"], json!({ "conveyors": 1, "robots": 1 }));
        assert!(valid(&user));
        // Another version of the drafted library hasn't what only the draft has.
        moved(&place, 2, json!([{ "name": "Belt", "parent": "Station" }]), &[]);
        let refusal = refused(&user, "use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 }));
        assert!(refusal.to_string().contains("conveyors/Roller"), "{refusal}");
    }
}

/// A waiting request of an agent's whose line is about `every conveyors/Belt`.
fn asked_about_belts(place: &Place) {
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "add_request", json!({ "path": "line.json", "reason": "belts work", "drafts": [{ "id": "busy", "text": "every conveyors/Belt.working_share since start >= 10%", "scenarios": ["With breakdowns"] }] }));
    ok(&agent, "release_model", json!({ "path": "line.json" }));
}

/// The last thing said in the first request's thread, and its line.
fn told(place: &Place) -> (String, String) {
    let request = &place.model()["requests"][0];
    let said = request["thread"].as_array().and_then(|thread| thread.last()).map(|said| said["comment"].as_str().unwrap_or_default().to_string());
    (said.unwrap_or_default(), request["drafts"][0]["text"].as_str().unwrap_or_default().to_string())
}

#[test]
fn a_waiting_request_says_when_a_library_renames_what_its_line_names() {
    let break_it = |place: &Place, user: &Catalogue| {
        let mut model = place.model();
        model["instances"][1]["attributes"]["capacity"] = json!(0);
        ok(user, "write_model", json!({ "path": "line.json", "text": model.to_string(), "overwrite": true }));
        assert!(!valid(user));
    };
    type Rename = fn(&Place, &Catalogue);
    let upgrade: Rename = |place, user| {
        moved(place, 2, json!([{ "name": "Lines/Belt", "parent": "Station" }, { "name": "Fast belt", "parent": "Lines/Belt" }]), &[("Belt", "Lines/Belt")]);
        ok(user, "use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 }));
    };
    let publishing: Rename = |place, user| {
        in_draft(user, "add_classes", json!({ "classes": [{ "name": "Roller", "parent": "Station" }] }));
        moved(place, 2, json!([{ "name": "Lines/Belt", "parent": "Station" }, { "name": "Fast belt", "parent": "Lines/Belt" }]), &[("Belt", "Lines/Belt")]);
        publish(user).unwrap();
    };
    let in_the_draft: Rename = |_, user| {
        in_draft(user, "rename_class", json!({ "name": "Belt", "to": "Lines/Belt" }));
    };
    for (name, rename, broken) in [("told-upgrade", upgrade, false), ("told-publish", publishing, false), ("told-draft", in_the_draft, false), ("told-broken", in_the_draft, true)] {
        let place = Place::new(name);
        let user = place.open(Source::Cli);
        asked_about_belts(&place);
        if broken {
            break_it(&place, &user);
        }
        rename(&place, &user);
        let (said, line) = told(&place);
        assert_eq!(line, "every conveyors/Lines/Belt.working_share since start >= 10%", "{name}");
        assert!(said.contains("changed `busy` from `every conveyors/Belt."), "{name}: {said}");
    }
    // Thrown away on a model with problems, the class gets its name back, said too.
    let place = Place::new("told-discard");
    let user = place.open(Source::Cli);
    in_the_draft(&place, &user);
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "x", "doing": "y" }));
    ok(&agent, "add_request", json!({ "path": "line.json", "reason": "belts work", "drafts": [{ "id": "busy", "text": "every conveyors/Lines/Belt.working_share since start >= 10%", "scenarios": ["With breakdowns"] }] }));
    ok(&agent, "release_model", json!({ "path": "line.json" }));
    break_it(&place, &user);
    discard(&user);
    let (said, line) = told(&place);
    assert_eq!(line, "every conveyors/Belt.working_share since start >= 10%");
    assert!(said.contains("changed `busy` from"), "{said}");
}
