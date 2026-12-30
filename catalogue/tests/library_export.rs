//! Exporting and importing libraries, versions meeting answered, and listing installed libraries
//! (ADR 0040, spec issue 339, PR A3): a `.crablib` carrying what the library builds on, imported
//! into another crabsim with clashes chosen per version, a newer format refused, an agent's import
//! proposed as a request, a use_library request answering where versions meet, and
//! `list_libraries` only while the user has switched it on.

mod common;

use common::{TempFolder, TempProject};
use crabsim_catalogue::{Catalogue, Source};
use serde_json::{json, Value};

/// A models folder and crabsim's own folder beside it.
struct Place {
    folder: TempProject,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        let home = TempFolder::new(&format!("{name}-home"));
        let place = Place { folder: TempProject::with_home(name, &home), home };
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        self.folder.open(source)
    }

    /// Installs a library version in crabsim's home, with `files` beside its `library.json`.
    fn install(&self, file: &Value, files: &[(&str, &str)]) {
        let folder = format!("libraries/{}/v{}", file["name"].as_str().unwrap(), file["version"]);
        self.home.write(&format!("{folder}/library.json"), &serde_json::to_string_pretty(file).unwrap());
        for (name, text) in files {
            self.home.write(&format!("{folder}/{name}"), text);
        }
    }

    fn saved(&self) -> Value {
        serde_json::from_str(&self.folder.read("line.json")).unwrap()
    }
}

fn conveyors(version: u32, description: &str) -> Value {
    json!({ "format_version": 1, "name": "conveyors", "version": version, "description": description,
        "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": "00:00:04" } }] })
}

/// Robots 1 builds on conveyors 1, with a code module's source and its built module beside it.
fn robots() -> Value {
    json!({ "format_version": 1, "name": "robots", "version": 1, "description": "Welding robots\nand their cells", "libraries": { "conveyors": 1 },
        "classes": [{ "name": "Welding/Loader", "parent": "conveyors/Belt" }] })
}

const ROBOT_FILES: [(&str, &str); 3] = [("robots/src/lib.rs", "// the robots' code\n"), ("robots.wasm", "not really a module"), ("robots/target/debug/junk", "build output")];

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

/// What each version an import brings came to, as `library version: outcome`.
fn outcomes(imported: &Value) -> Vec<String> {
    imported["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|library| {
            let at = library.get("installed_as").map(|at| format!(" as {at}")).unwrap_or_default();
            format!("{} {}: {}{at}", library["library"].as_str().unwrap(), library["version"], library["outcome"].as_str().unwrap())
        })
        .collect()
}

/// Robots 1 and conveyors 1 exported from one crabsim into `<name>-from`'s models folder.
fn exported(name: &str) -> (Place, std::path::PathBuf) {
    let from = Place::new(&format!("{name}-from"));
    from.install(&conveyors(1, "Belts"), &[]);
    from.install(&robots(), &ROBOT_FILES);
    let written = ok(&from.open(Source::Cli), "export_library", json!({ "library": "robots" }));
    let file = from.folder.join("robots-v1.crablib");
    assert_eq!(written["file"], file.display().to_string(), "the latest version, beside the crabsim file: {written}");
    assert_eq!(written["libraries"], json!([{ "library": "robots", "version": 1 }, { "library": "conveyors", "version": 1 }]));
    (from, file)
}

#[test]
fn a_library_goes_to_another_crabsim_with_what_it_builds_on() {
    let (_from, file) = exported("export");
    let to = Place::new("export-to");
    let user = to.open(Source::Cli);
    let imported = ok(&user, "import_library", json!({ "file": file.display().to_string() }));
    assert_eq!(imported["imported"], true, "{imported}");
    assert_eq!(outcomes(&imported), ["robots 1: added", "conveyors 1: added"]);
    assert!(imported.get("warnings").is_none(), "the same crabsim: {imported}");
    // Its sources and built module came along, its build output didn't.
    assert_eq!(to.home.read("libraries/robots/v1/robots/src/lib.rs"), "// the robots' code\n");
    assert_eq!(to.home.read("libraries/robots/v1/robots.wasm"), "not really a module");
    assert!(!to.home.join("libraries/robots/v1/robots/target").exists());
    assert!(to.home.join("libraries/conveyors/v1/library.json").is_file());
    assert!(!to.folder.work().read_dir().unwrap().flatten().any(|entry| entry.file_name().to_string_lossy().starts_with("importing")), "nothing unpacked is left");

    // The same again is passed over, and a model there can use it.
    let again = ok(&user, "import_library", json!({ "file": file.display().to_string() }));
    assert_eq!(outcomes(&again), ["robots 1: same", "conveyors 1: same"]);
    ok(&user, "use_library", json!({ "path": "line.json", "library": "robots", "version": 1 }));
    assert_eq!(to.saved()["libraries"], json!({ "robots": 1 }));

    // The built-in classes, and a version not installed, aren't exported.
    let built_in = refused(&user, "export_library", json!({ "library": "crabsim" }));
    assert!(message(&built_in).contains("built-in"), "{built_in}");
    let missing = refused(&user, "export_library", json!({ "library": "robots", "version": 4 }));
    assert!(message(&missing).contains("isn't installed"), "{missing}");
}

#[test]
fn a_clash_is_answered_per_version_and_nothing_is_imported_until_it_is() {
    let (_from, file) = exported("clash");
    let file = file.display().to_string();
    let to = Place::new("clash-to");
    to.install(&conveyors(1, "Other belts"), &[]);
    let user = to.open(Source::Cli);

    let unanswered = ok(&user, "import_library", json!({ "file": file }));
    assert_eq!(unanswered["imported"], false, "{unanswered}");
    assert_eq!(outcomes(&unanswered), ["robots 1: added", "conveyors 1: clash"]);
    assert!(!to.home.join("libraries/robots").exists(), "nothing is imported while a clash is unanswered");
    let wrong = refused(&user, "import_library", json!({ "file": file, "clashes": [{ "library": "robots", "version": 1, "choice": "replace" }] }));
    assert!(message(&wrong).contains("isn't a clash of this import: the clashes are `conveyors` version 1"), "{wrong}");

    // Keeping both installs the imported one as the next free version, which robots then names.
    let kept = ok(&user, "import_library", json!({ "file": file, "clashes": [{ "library": "conveyors", "version": 1, "choice": "keep_both" }] }));
    assert_eq!(outcomes(&kept), ["robots 1: added", "conveyors 1: kept_both as 2"]);
    let robots: Value = serde_json::from_str(&to.home.read("libraries/robots/v1/library.json")).unwrap();
    assert_eq!(robots["libraries"], json!({ "conveyors": 2 }));
    let second: Value = serde_json::from_str(&to.home.read("libraries/conveyors/v2/library.json")).unwrap();
    assert_eq!((second["version"].clone(), second["description"].clone()), (json!(2), json!("Belts")));
    assert!(to.home.read("libraries/conveyors/v1/library.json").contains("Other belts"));
}

#[test]
fn replacing_and_using_the_existing_one() {
    let (_from, file) = exported("replace");
    let file = file.display().to_string();
    for (choice, kept) in [("replace", "Belts"), ("use_existing", "Other belts")] {
        let to = Place::new(&format!("{choice}-to"));
        to.install(&conveyors(1, "Other belts"), &[]);
        let imported = ok(&to.open(Source::Cli), "import_library", json!({ "file": file, "clashes": [{ "library": "conveyors", "version": 1, "choice": choice }] }));
        let outcome = if choice == "replace" { "replaced" } else { "used_existing" };
        assert_eq!(outcomes(&imported), ["robots 1: added".to_string(), format!("conveyors 1: {outcome}")]);
        assert!(to.home.read("libraries/conveyors/v1/library.json").contains(kept), "{choice}");
        let robots: Value = serde_json::from_str(&to.home.read("libraries/robots/v1/library.json")).unwrap();
        assert_eq!(robots["libraries"], json!({ "conveyors": 1 }), "{choice}");
    }
}

#[test]
fn a_folder_imports_too_and_a_newer_format_is_refused() {
    let (from, _) = exported("folder");
    let to = Place::new("folder-to");
    let user = to.open(Source::Cli);
    // One version's folder: what it builds on must be installed.
    let alone = from.home.join("libraries/robots/v1").display().to_string();
    let missing = refused(&user, "import_library", json!({ "file": alone }));
    assert!(message(&missing).contains("builds on `conveyors` version 1, which it doesn't hold and isn't installed"), "{missing}");
    ok(&user, "import_library", json!({ "file": from.home.join("libraries/conveyors/v1").display().to_string() }));
    let imported = ok(&user, "import_library", json!({ "file": alone }));
    assert_eq!(outcomes(&imported), ["robots 1: added"]);

    // An unpacked .crablib from an older crabsim is as good as one's own, one from a newer crabsim
    // warns, and one of a newer format is refused.
    let unpacked = TempFolder::new("folder-unpacked");
    unpacked.write("conveyors/v1/library.json", &conveyors(1, "Belts").to_string());
    let manifest = |crabsim: &str, library_format: u64| {
        json!({ "crablib": 1, "library": "conveyors", "version": 1, "crabsim": crabsim, "library_format": library_format, "model_format": 3, "code_interface": "1.0",
            "libraries": [{ "library": "conveyors", "version": 1 }] })
    };
    unpacked.write("crablib.json", &manifest("0.0.1", 1).to_string());
    let older = ok(&user, "import_library", json!({ "file": unpacked.path.display().to_string() }));
    assert!(older["warnings"].as_array().is_none_or(Vec::is_empty), "{older}");
    for (crabsim, format) in [("0.10.0", 1), ("nightly", 1)] {
        unpacked.write("crablib.json", &manifest(crabsim, format).to_string());
        let newer = ok(&user, "import_library", json!({ "file": unpacked.path.display().to_string() }));
        assert!(newer["warnings"][0].as_str().unwrap().contains(&format!("was exported by crabsim {crabsim}")), "{newer}");
    }
    unpacked.write("crablib.json", &manifest("9.0.0", 3).to_string());
    let newer = refused(&user, "import_library", json!({ "file": unpacked.path.display().to_string() }));
    assert!(message(&newer).contains("library file format version 3, and this crabsim reads 2: update crabsim"), "{newer}");
}

#[test]
fn a_crablib_naming_a_file_outside_itself_is_refused() {
    use std::io::Write;
    let place = Place::new("zip-slip");
    let file = place.folder.join("evil.crablib");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    zip.start_file("../../escaped.txt", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(b"out").unwrap();
    zip.finish().unwrap();
    let refusal = refused(&place.open(Source::Cli), "import_library", json!({ "file": "evil.crablib" }));
    assert!(message(&refusal).contains("a name outside the library"), "{refusal}");
    assert!(!place.folder.path.parent().unwrap().join("escaped.txt").exists());
}

#[test]
fn an_agent_proposes_an_import_and_the_users_accepting_imports_it() {
    let (_from, file) = exported("agent-import");
    let to = Place::new("agent-import-to");
    to.install(&conveyors(1, "Other belts"), &[]);
    std::fs::copy(&file, to.folder.join("robots-v1.crablib")).unwrap();
    let agent = to.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "robots", "doing": "importing them" }));
    let propose = |import: Value| common::call(&agent, "add_request", json!({ "path": "line.json", "reason": "the line welds", "import_library": import }));

    // Only a file beside the crabsim file, its clashes answered.
    let outside = propose(json!({ "file": file.display().to_string() })).unwrap_err();
    assert!(outside.message.contains("isn't a .crablib or folder beside the crabsim file"), "{outside}");
    let unanswered = propose(json!({ "file": "robots-v1.crablib" })).unwrap_err();
    assert!(unanswered.message.contains("`conveyors` version 1 is installed already with other files: answer each in the entry's `clashes`"), "{unanswered}");
    propose(json!({ "file": "robots-v1.crablib", "clashes": [{ "library": "conveyors", "version": 1, "choice": "keep_both" }] })).unwrap();
    assert!(!to.home.join("libraries/robots").exists(), "proposed, not imported");
    let status = ok(&agent, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][0]["import_library"], json!({ "file": "robots-v1.crablib", "clashes": [{ "library": "conveyors", "version": 1, "choice": "keep_both" }] }), "{status}");

    let answered = ok(&to.open(Source::Cli), "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(outcomes(&answered["imported"]), ["robots 1: added", "conveyors 1: kept_both as 2"]);
    assert!(to.home.join("libraries/conveyors/v2/library.json").is_file());
    // The model is as it was, so the agent's claim goes on without reading it again.
    ok(&agent, "set_model_description", json!({ "path": "line.json", "description": "welds" }));
}

#[test]
fn the_user_accepts_with_other_choices_than_the_agent_proposed() {
    let (_from, file) = exported("own-choices");
    let to = Place::new("own-choices-to");
    to.install(&conveyors(1, "Other belts"), &[]);
    to.install(&conveyors(2, "Faster belts"), &[]);
    std::fs::copy(&file, to.folder.join("robots-v1.crablib")).unwrap();
    let user = to.open(Source::Cli);
    ok(&user, "use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 }));
    let agent = to.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "robots", "doing": "asking for them" }));
    let keep_both = json!([{ "library": "conveyors", "version": 1, "choice": "keep_both" }]);
    ok(&agent, "add_request", json!({ "path": "line.json", "reason": "the line welds", "import_library": { "file": "robots-v1.crablib", "clashes": keep_both.clone() } }));

    // Choices go with accepting, and only where the request has any.
    let existing = json!([{ "library": "conveyors", "version": 1, "choice": "use_existing" }]);
    let declining = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "decline", "comment": "no", "clashes": existing }));
    assert!(message(&declining).contains("go with `accept`"), "{declining}");
    let not_asked = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept", "versions": { "conveyors": "keep" } }));
    assert!(message(&not_asked).contains("`r1` doesn't ask to use a library"), "{not_asked}");
    let twice = json!([existing[0], keep_both[0]]);
    let twice = refused(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept", "clashes": twice }));
    assert!(message(&twice).contains("two choices for `conveyors` version 1"), "{twice}");
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept", "clashes": existing }));
    assert_eq!(outcomes(&answered["imported"]), ["robots 1: added", "conveyors 1: used_existing"]);
    assert_eq!(to.saved()["requests"][0]["import_library"]["clashes"], existing, "the file says what was accepted");
    // The agent hears that it wasn't its own proposal.
    let told = ok(&agent, "get_status", json!({ "path": "line.json" }))["unseen_answers"].to_string();
    assert!(told.contains("chose `use_existing` for `conveyors` version 1, not `keep_both`"), "{told}");

    ok(&agent, "add_request", json!({ "path": "line.json", "reason": "the line welds", "use_library": { "library": "robots", "version": 1, "versions": { "conveyors": "keep" } } }));
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept", "versions": { "conveyors": 2 } }));
    assert_eq!(answered["library_used"]["versions"], json!({ "conveyors": 2 }), "{answered}");
    let thread = &to.saved()["requests"][1]["thread"];
    assert_eq!(thread[0]["comment"], "chose version 2 where versions of `conveyors` meet, not `keep`", "{thread}");
    assert_eq!(to.saved()["libraries"], json!({ "conveyors": 2, "robots": { "version": 1, "uses": { "conveyors": 2 } } }));
}

#[test]
fn an_agent_answers_where_versions_would_meet_in_its_use_library_request() {
    let place = Place::new("meet");
    place.install(&conveyors(1, "Belts"), &[]);
    place.install(&conveyors(2, "Faster belts"), &[]);
    place.install(&robots(), &[]);
    let user = place.open(Source::Cli);
    ok(&user, "use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 }));
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "robots", "doing": "asking for them" }));
    let propose = |using: Value| common::call(&agent, "add_request", json!({ "path": "line.json", "reason": "the line welds", "use_library": using }));
    let unanswered = propose(json!({ "library": "robots", "version": 1 })).unwrap_err();
    assert!(
        unanswered.message.contains("versions of `conveyors` would meet (the model version 2, `robots` version 1): `\"conveyors\": \"keep\"` keeps them all, the others' classes named `conveyors@1/<path>`, or `\"conveyors\": <version>` uses one of 1 and 2; answer them in the use_library entry's `versions`"),
        "{unanswered}"
    );
    propose(json!({ "library": "robots", "version": 1, "versions": { "conveyors": "keep" } })).unwrap();
    let answered = ok(&user, "answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["library_used"], json!({ "library": "robots", "version": 1, "versions": { "conveyors": "keep" } }), "{answered}");
    assert_eq!(place.saved()["libraries"], json!({ "conveyors": { "version": 2, "kept": [1] }, "robots": 1 }));
}

#[test]
fn list_libraries_is_the_agents_only_while_the_user_switched_it_on() {
    let place = Place::new("listing");
    place.install(&conveyors(1, "Belts"), &[]);
    place.install(&conveyors(2, "Faster belts"), &[]);
    place.install(&robots(), &[]);
    let agent = place.open(Source::Mcp);
    let off = refused(&agent, "list_libraries", json!({}));
    assert_eq!(off["kind"], "not_allowed", "{off}");
    assert!(message(&off).contains("switched off for agents"), "{off}");
    let switching = refused(&agent, "switch_operation", json!({ "operation": "list_libraries", "on": true }));
    assert!(message(&switching).contains("only for the user"), "{switching}");

    let user = place.open(Source::Cli);
    let not_switched = refused(&user, "switch_operation", json!({ "operation": "get_library", "on": true }));
    assert!(message(&not_switched).contains("the operations that are, are list_libraries"), "{not_switched}");
    ok(&user, "switch_operation", json!({ "operation": "list_libraries", "on": true }));
    assert!(agent.switched_on("list_libraries"));
    let listed = ok(&agent, "list_libraries", json!({}));
    assert_eq!(
        listed["libraries"],
        json!([{ "library": "conveyors", "versions": [1, 2], "description": "Faster belts" }, { "library": "robots", "versions": [1], "description": "Welding robots" }])
    );
    ok(&user, "switch_operation", json!({ "operation": "list_libraries", "on": false }));
    assert_eq!(refused(&agent, "list_libraries", json!({}))["kind"], "not_allowed");
}
