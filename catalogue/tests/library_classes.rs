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
