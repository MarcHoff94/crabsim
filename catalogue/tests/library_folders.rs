//! Library folders (ADR 0049, spec issue 478, F9): a version published on one computer reaches
//! another through a shared folder, which offers it without changing a model; one can be skipped;
//! two people publishing at once never write over each other; a locked library takes nothing, but its
//! draft can become a library of one's own; and two libraries that share only a name are never mixed.

mod common;

use common::TempFolder;
use crabsim_catalogue::{make_file, Catalogue, ErrorKind, Settings, Source, LIBRARY_FOLDERS_FILE};
use serde_json::{json, Value};
use std::path::PathBuf;

/// A computer: crabsim's home and a project, in a models folder or a crabsim file.
struct Desk {
    folder: TempFolder,
    home: TempFolder,
    project: PathBuf,
}

const LINE: &str = r#"{"format_version":3,"libraries":{"conveyors":1},"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"conveyors/Belt","position":{"x":3,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

const LIB: &str = "use crabsim_guest::*;\n\n#[hook]\npub fn speed(object: Object) -> f64 {\n    let _ = object;\n    1.0\n}\n";

fn conveyors(version: u32, seconds: u32) -> Value {
    json!({ "format_version": 1, "name": "conveyors", "version": version, "description": "Belts for boxes",
        "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": format!("00:00:{seconds:02}") } }] })
}

impl Desk {
    /// One whose `line.json` uses conveyors 1, installed there.
    fn new(name: &str) -> Desk {
        Desk::with(name, false, &conveyors(1, 4))
    }

    fn with(name: &str, in_file: bool, library: &Value) -> Desk {
        let folder = TempFolder::new(&format!("library-folders-{name}"));
        let project = if in_file { folder.join("Seat line.crabsim") } else { folder.path.clone() };
        if in_file {
            make_file(&project).unwrap();
        }
        let desk = Desk { home: TempFolder::new(&format!("library-folders-{name}-home")), folder, project };
        desk.install(library);
        desk.ok("write_model", json!({ "path": "line.json", "text": LINE }));
        desk
    }

    fn install(&self, library: &Value) {
        self.home.write(&format!("libraries/{}/v{}/library.json", library["name"].as_str().unwrap(), library["version"]), &library.to_string());
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.project, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }

    /// The user's own call.
    fn ok(&self, name: &str, input: Value) -> Value {
        ok(&self.open(Source::Cli), name, input)
    }

    fn err(&self, name: &str, input: Value) -> (ErrorKind, String) {
        let error = common::call(&self.open(Source::Cli), name, input).expect_err("should be refused");
        (error.kind, error.message)
    }

    fn uses(&self) -> Value {
        let model: Value = serde_json::from_str(&self.open(Source::Cli).folder().tree().read_text("line.json").unwrap()).unwrap();
        model["libraries"].clone()
    }

    fn share(&self, shared: &TempFolder) {
        self.ok("add_library_folder", json!({ "folder": shared.path }));
    }

    /// Drafts conveyors with `text` as its code, and asks to publish it, giving the request.
    fn ask(&self, text: &str, publish: Value) -> String {
        let agent = self.open(Source::Mcp);
        ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "drafting conveyors" }));
        let request = |entry: Value| {
            let mut change = json!({ "change": "add_request", "reason": "faster" });
            change.as_object_mut().unwrap().extend(entry.as_object().unwrap().clone());
            let status = {
                ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [change] }));
                ok(&agent, "get_status", json!({ "path": "line.json", "full": true }))
            };
            status["requests"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap().to_string()
        };
        let grant = request(json!({ "grant": "conveyors" }));
        self.ok("answer_request", json!({ "path": "line.json", "request": grant, "answer": "accept" }));
        ok(&agent, "write_code", json!({ "path": "line.json", "module": "conveyors", "file": "src/lib.rs", "text": text, "library": "conveyors" }));
        request(json!({ "publish": publish }))
    }

    fn accept(&self, request: &str) -> Value {
        self.ok("answer_request", json!({ "path": "line.json", "request": request, "answer": "accept" }))["published"].clone()
    }

    fn check(&self) -> Value {
        let checked = self.ok("check_libraries", json!({}));
        assert!(checked["libraries"].as_array().unwrap().len() == 1, "{checked}");
        checked["libraries"][0].clone()
    }

    fn library(&self, name: &str, version: u32) -> Value {
        serde_json::from_str(&self.home.read(&format!("libraries/{name}/v{version}/library.json"))).unwrap()
    }
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    common::assert_fits_unless_edited(catalogue, name, &output);
    output
}

fn files(shared: &TempFolder) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(&shared.path).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    files.sort();
    files
}

/// Ana's and Ben's computers, Ana's conveyors in the folder they share.
fn ana_and_ben(name: &str, in_file: bool) -> (Desk, Desk, TempFolder) {
    let shared = TempFolder::new(&format!("library-folders-{name}-shared"));
    let desk = |who: &str| Desk::with(&format!("{name}-{who}"), in_file, &conveyors(1, 4));
    let (ana, ben) = (desk("ana"), desk("ben"));
    ana.share(&shared);
    ben.share(&shared);
    let put = ana.ok("put_in_library_folder", json!({ "library": "conveyors" }));
    assert_eq!(put["versions"], json!([1]), "{put}");
    (ana, ben, shared)
}

#[test]
fn a_version_published_here_is_offered_there_and_changes_no_model_until_the_user_says_so() {
    for in_file in [false, true] {
        let (ana, ben, shared) = ana_and_ben(if in_file { "offer-file" } else { "offer" }, in_file);
        assert!(ben.check().get("update").is_none(), "nothing is newer yet");
        let published = ana.accept(&ana.ask(LIB, json!({ "library": "conveyors" })));
        assert_eq!((&published["version"], &published["folder"]), (&json!(2), &json!(shared.path)), "{published}");
        assert_eq!(files(&shared), ["conveyors-v1.crablib", "conveyors-v2.crablib"], "nothing half written is left");

        let offered = ben.check();
        assert_eq!((&offered["update"], &offered["folder"]), (&json!(2), &json!(shared.path)), "{offered}");
        assert_eq!(offered["models"], json!([{ "path": "line.json", "version": 1 }]), "{offered}");
        assert!(offered.get("others").is_none(), "it is the same library, though from before ids: {offered}");
        assert_eq!(ben.uses(), json!({ "conveyors": 1 }), "no model changes by looking");
        // It is installed by now, so the folder isn't needed any more.
        std::fs::remove_dir_all(&shared.path).unwrap();
        ben.ok("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 }));
        let gone = ben.ok("check_libraries", json!({}));
        assert!(gone["libraries"][0].get("update").is_none(), "{gone}");
        assert_eq!(gone["folders"][0]["folder"], json!(shared.path), "a folder that is gone is named: {gone}");
        assert_eq!(ben.library("conveyors", 2)["id"], ana.library("conveyors", 2)["id"], "both worked out the same id");
    }
}

#[test]
fn a_skipped_version_isnt_offered_until_a_later_one_comes() {
    for in_file in [false, true] {
        let (ana, ben, _shared) = ana_and_ben(if in_file { "skip-file" } else { "skip" }, in_file);
        ana.accept(&ana.ask(LIB, json!({ "library": "conveyors" })));
        let skipped = ben.ok("skip_library_version", json!({ "library": "conveyors", "version": 2 }));
        assert_eq!(skipped["skipped"], 2, "{skipped}");
        assert_eq!(ben.check()["skipped"], true);
        ben.ok("skip_library_version", json!({ "library": "conveyors", "version": 2, "skip": false }));
        assert!(ben.check().get("skipped").is_none());
        ben.ok("skip_library_version", json!({ "library": "conveyors", "version": 2 }));

        ana.accept(&ana.ask(&LIB.replace("1.0", "2.0"), json!({ "library": "conveyors" })));
        let later = ben.check();
        assert_eq!(later["update"], 3, "{later}");
        assert!(later.get("skipped").is_none(), "{later}");
        ben.ok("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 3 }));
    }
}

#[test]
fn publishing_while_someone_else_did_is_said_and_the_draft_becomes_the_version_after() {
    let (ana, ben, shared) = ana_and_ben("meanwhile", false);
    let waiting = ben.ask(&LIB.replace("1.0", "3.0"), json!({ "library": "conveyors" }));
    ana.accept(&ana.ask(LIB, json!({ "library": "conveyors" })));
    let anas = std::fs::read(shared.join("conveyors-v2.crablib")).unwrap();

    let (kind, message) = ben.err("answer_request", json!({ "path": "line.json", "request": waiting, "answer": "accept" }));
    assert_eq!(kind, ErrorKind::Conflict, "{message}");
    assert!(message.contains("version 2 already, published since"), "{message}");
    assert_eq!(ben.library("conveyors", 2), ana.library("conveyors", 2), "Ana's is installed now");
    assert_eq!(ben.uses(), json!({ "conveyors": 1 }));

    // Asked again, it is the next one, by the rules for drafts of an older version (issue 380).
    ben.ok("answer_request", json!({ "path": "line.json", "request": waiting, "answer": "decline", "comment": "Ana was first" }));
    let agent = ben.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "publishing" }));
    ok(&agent, "read_model", json!({ "path": "line.json" }));
    ok(&agent, "edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "faster", "publish": { "library": "conveyors" } }] }));
    let published = ben.accept("r3");
    assert_eq!(published["version"], 3, "{published}");
    assert_eq!(files(&shared), ["conveyors-v1.crablib", "conveyors-v2.crablib", "conveyors-v3.crablib"]);
    assert_eq!(std::fs::read(shared.join("conveyors-v2.crablib")).unwrap(), anas, "what lies there is never written over");
}

#[test]
fn a_library_whose_folder_cant_be_reached_isnt_published() {
    let (ana, _ben, shared) = ana_and_ben("unreachable", false);
    let waiting = ana.ask(LIB, json!({ "library": "conveyors" }));
    let away = shared.path.with_extension("away");
    std::fs::rename(&shared.path, &away).unwrap();
    let (kind, message) = ana.err("answer_request", json!({ "path": "line.json", "request": waiting, "answer": "accept" }));
    assert_eq!(kind, ErrorKind::RunError, "{message}");
    assert!(message.contains("can't be reached") && message.contains("stays waiting"), "{message}");
    assert!(!ana.home.join("libraries/conveyors/v2").exists());
    let folders = ana.ok("get_library_folders", json!({}));
    assert_eq!(folders["folders"][0]["own"], true, "{folders}");
    assert!(folders["folders"][1]["problem"].is_string(), "{folders}");
    std::fs::rename(&away, &shared.path).unwrap();
    assert_eq!(ana.accept(&waiting)["version"], 2);
}

#[test]
fn a_locked_library_takes_nothing_but_its_draft_becomes_a_library_of_ones_own() {
    for in_file in [false, true] {
        let (ana, ben, shared) = ana_and_ben(if in_file { "locked-file" } else { "locked" }, in_file);
        let locked = ana.ok("lock_library", json!({ "library": "conveyors", "locked": true }));
        assert_eq!(locked["folder"], json!(shared.path), "{locked}");
        assert!(locked["locked"]["at"].as_str().is_some_and(|at| at.ends_with('Z')), "{locked}");
        assert_eq!(ben.check()["locked"], locked["locked"], "everyone sees who and when");

        let waiting = ben.ask(LIB, json!({ "library": "conveyors" }));
        let accept = json!({ "path": "line.json", "request": waiting, "answer": "accept" });
        let (kind, message) = ben.err("answer_request", accept.clone());
        assert_eq!(kind, ErrorKind::Locked, "{message}");
        assert_eq!(files(&shared), ["conveyors-v1.crablib", "conveyors.locked"]);

        // As a library of Ben's own, which the model uses in its place.
        let mut own = accept.clone();
        own["publish_as"] = json!("conveyors");
        let (_, message) = ben.err("answer_request", own.clone());
        assert!(message.contains("needs another name"), "{message}");
        own["publish_as"] = json!("bens_belts");
        let answered = ben.ok("answer_request", own);
        assert_eq!(answered["published"], json!({ "library": "bens_belts", "version": 1, "built": false, "from_draft": true, "was": "conveyors" }), "{answered}");
        assert_eq!(ben.uses(), json!({ "bens_belts": 1 }));
        let user = ben.open(Source::Cli);
        let tree = user.folder().tree();
        assert!(tree.read_text("line.json").unwrap().contains("bens_belts/Belt"));
        assert!(!tree.has_file("libraries/conveyors/drafts/line/library.json"), "the draft went with it");
        assert_eq!(tree.read_text("libraries/bens_belts/v1/bens_belts/src/lib.rs").unwrap(), LIB);
        ok(&user, "validate_model", json!({ "path": "line.json" }));
        let own = ben.library("bens_belts", 1);
        assert_eq!((&own["name"], &own["code"]), (&json!("bens_belts"), &json!(["bens_belts"])), "{own}");
        assert_eq!(own["id"].as_str().map(str::len), Some(32), "{own}");

        // Unlocked, by anyone, the library takes versions again.
        ben.ok("lock_library", json!({ "library": "conveyors", "locked": false }));
        assert_eq!(files(&shared), ["conveyors-v1.crablib"]);
        assert_eq!(ana.accept(&ana.ask(LIB, json!({ "library": "conveyors" })))["version"], 2);
    }
}

#[test]
fn an_agent_can_ask_to_publish_a_draft_as_a_new_library() {
    let desk = Desk::new("own");
    let agent = desk.open(Source::Mcp);
    let waiting = desk.ask(LIB, json!({ "from": "conveyors", "library": "own_belts" }));
    let status = ok(&agent, "get_status", json!({ "path": "line.json", "full": true }));
    assert_eq!(status["requests"][1]["publish"], json!({ "from": "conveyors", "library": "own_belts", "version": 1 }), "{status}");
    assert_eq!(desk.accept(&waiting)["library"], "own_belts");
    assert_eq!(desk.uses(), json!({ "own_belts": 1 }));
    let undone = desk.ok("undo_model", json!({ "path": "line.json" }));
    assert_eq!(desk.uses(), json!({ "conveyors": 1 }), "{undone}");
}

#[test]
fn a_library_that_still_brings_the_one_a_draft_was_of_is_named() {
    let desk = Desk::new("still-brought");
    desk.install(&json!({ "format_version": 1, "name": "robots", "version": 1, "libraries": { "conveyors": 1 }, "classes": [{ "name": "Loader", "parent": "conveyors/Belt" }] }));
    desk.ok("use_library", json!({ "path": "line.json", "library": "robots", "version": 1 }));
    let published = desk.accept(&desk.ask(LIB, json!({ "from": "conveyors", "library": "own_belts" })));
    assert_eq!(published["still_brought_by"], json!(["robots"]), "{published}");
}

#[test]
fn a_library_locked_in_crabsim_alone_isnt_published_either() {
    let desk = Desk::new("own-lock");
    let waiting = desk.ask(LIB, json!({ "library": "conveyors" }));
    let locked = desk.ok("lock_library", json!({ "library": "conveyors", "locked": true }));
    let folder = locked["folder"].clone();
    // Whoever locked it first stays named.
    assert_eq!(desk.ok("lock_library", json!({ "library": "conveyors", "locked": true, "folder": folder })), locked);
    let (kind, _) = desk.err("answer_request", json!({ "path": "line.json", "request": waiting, "answer": "accept" }));
    assert_eq!(kind, ErrorKind::Locked);
    desk.ok("lock_library", json!({ "library": "conveyors", "locked": false }));
    assert!(desk.accept(&waiting).get("folder").is_none(), "it lies in no library folder");
}

#[test]
fn unlocking_a_library_put_in_a_folder_after_it_was_locked_unlocks_it_here_too() {
    let desk = Desk::new("locked-before");
    let shared = TempFolder::new("library-folders-locked-before-shared");
    desk.ok("lock_library", json!({ "library": "conveyors", "locked": true }));
    desk.share(&shared);
    desk.ok("put_in_library_folder", json!({ "library": "conveyors" }));
    assert!(desk.check()["locked"].is_object());
    desk.ok("lock_library", json!({ "library": "conveyors", "locked": false }));
    assert!(desk.check().get("locked").is_none());
    assert_eq!(desk.accept(&desk.ask(LIB, json!({ "library": "conveyors" })))["version"], 2);
}

#[test]
fn two_libraries_that_share_only_a_name_are_never_taken_for_each_other() {
    let shared = TempFolder::new("library-folders-other-shared");
    let ana = Desk::new("other-ana");
    ana.share(&shared);
    ana.ok("put_in_library_folder", json!({ "library": "conveyors" }));
    ana.accept(&ana.ask(LIB, json!({ "library": "conveyors" })));

    // Ben's conveyors are Ben's own work.
    let ben = Desk::with("other-ben", false, &conveyors(1, 9));
    ben.share(&shared);
    let checked = ben.check();
    assert!(checked.get("update").is_none() && checked.get("folder").is_none(), "{checked}");
    assert_eq!(checked["others"], json!([{ "folder": shared.path, "certain": true }]), "{checked}");
    let folders = ben.ok("get_library_folders", json!({}));
    assert_eq!(folders["folders"][1]["libraries"][0]["compared"], "another", "{folders}");
    assert_eq!(folders["folders"][1]["libraries"][0]["description"], "Belts for boxes", "{folders}");
    let (kind, message) = ben.err("put_in_library_folder", json!({ "library": "conveyors" }));
    assert_eq!(kind, ErrorKind::AlreadyExists, "{message}");
    let (kind, message) = ben.err("import_library", json!({ "file": shared.join("conveyors-v2.crablib") }));
    assert_eq!(kind, ErrorKind::AlreadyExists, "{message}");
    assert!(message.contains("share only the name"), "{message}");
    // Ben's next version goes nowhere near Ana's.
    let published = ben.accept(&ben.ask(LIB, json!({ "library": "conveyors" })));
    assert!(published.get("folder").is_none(), "{published}");
    assert_eq!(files(&shared), ["conveyors-v1.crablib", "conveyors-v2.crablib"]);

    // Ana's project on Ben's computer: its own copies count, Ben's installed library doesn't.
    let visiting = Desk { folder: TempFolder::new("library-folders-visiting"), project: ana.project.clone(), home: ben.home };
    let checked = visiting.check();
    assert_eq!(checked["others"], json!([{ "certain": true }]), "{checked}");
    assert_eq!(checked["models"][0]["version"], 2, "{checked}");
    assert!(checked.get("update").is_none(), "{checked}");
    drop(visiting.folder);
}

#[test]
fn a_model_two_versions_behind_gets_each_on_the_way_and_none_past_a_gap() {
    let (ana, ben, shared) = ana_and_ben("gap", false);
    for speed in ["1.5", "2.5", "3.5"] {
        ana.accept(&ana.ask(&LIB.replace("1.0", speed), json!({ "library": "conveyors" })));
    }
    std::fs::remove_file(shared.join("conveyors-v3.crablib")).unwrap();
    let checked = ben.check();
    assert_eq!(checked["update"], 2, "{checked}");
    assert!(checked["problem"].as_str().unwrap().contains("version 3 is nowhere to be found"), "{checked}");
}

#[test]
fn library_folders_are_kept_for_the_computer_and_only_the_user_has_them() {
    let desk = Desk::new("list");
    let shared = TempFolder::new("library-folders-list-shared");
    desk.share(&shared);
    assert!(desk.home.join(LIBRARY_FOLDERS_FILE).is_file());
    let (kind, _) = desk.err("add_library_folder", json!({ "folder": shared.path }));
    assert_eq!(kind, ErrorKind::AlreadyExists);
    let (kind, _) = desk.err("add_library_folder", json!({ "folder": "Libraries" }));
    assert_eq!(kind, ErrorKind::InvalidInput);
    let (kind, _) = desk.err("add_library_folder", json!({ "folder": shared.join("nowhere") }));
    assert_eq!(kind, ErrorKind::NotFound);
    let (kind, _) = desk.err("add_library_folder", json!({ "folder": desk.home.join("libraries") }));
    assert_eq!(kind, ErrorKind::InvalidInput);
    let listed = desk.ok("get_library_folders", json!({ "look": false }));
    assert_eq!((&listed["folders"][0]["own"], &listed["folders"][1]), (&json!(true), &json!({ "folder": shared.path, "libraries": [] })), "{listed}");
    let left = desk.ok("remove_library_folder", json!({ "folder": shared.path }));
    assert_eq!(left["folders"], json!([]));

    let agent = desk.open(Source::Mcp);
    for operation in ["get_library_folders", "check_libraries"] {
        assert!(common::call(&agent, operation, json!({})).expect_err("the user's").message.contains("only for the user"));
    }
}

#[test]
fn a_check_doesnt_keep_a_crabsim_file_open_and_can_be_given_up() {
    let (_ana, ben, _shared) = ana_and_ben("aside", true);
    let user = ben.open(Source::Cli);
    let check = user.library_check().unwrap();
    assert_eq!(check.run(&|| true).unwrap_err().kind, ErrorKind::Cancelled);
    drop(user);
    assert!(!ben.folder.join("~$Seat line.crabsim").exists(), "the file is closed");
    check.run(&|| false).unwrap();
}

/// Prints what the check costs on a project with a model of 3.4 MB and 30 small ones, using 20
/// libraries that lie in a library folder in 5 versions each.
#[test]
#[ignore = "a measurement, printed: run it on demand in release"]
fn how_long_a_check_takes() {
    let shared = TempFolder::new("library-folders-long-shared");
    let library = |n: usize, version: u32| {
        let classes: Vec<Value> = (0..40).map(|class| json!({ "name": format!("Belt {class}"), "parent": "Station", "attributes": { "process_time": format!("{}", version + class) } })).collect();
        json!({ "format_version": 1, "name": format!("belts_{n}"), "version": version, "classes": classes })
    };
    let (ana, ben) = (Desk::new("long-ana"), Desk::new("long-ben"));
    ana.share(&shared);
    for n in 0..20 {
        (1..=5).for_each(|version| ana.install(&library(n, version)));
        ana.ok("put_in_library_folder", json!({ "library": format!("belts_{n}") }));
        ben.install(&library(n, 1));
    }
    let stations: Vec<Value> = (0..14_000).map(|n| json!({ "name": format!("Station {n}"), "class": "Station", "stream": n, "position": { "x": n % 100, "y": n / 100 }, "attributes": { "process_time": "8", "capacity": 2, "description": "one of a great many" } })).collect();
    let used: serde_json::Map<String, Value> = (0..20).map(|n| (format!("belts_{n}"), json!(1))).collect();
    ben.ok("write_model", json!({ "path": "large.json", "text": json!({ "format_version": 4, "libraries": used, "instances": stations }).to_string() }));
    for n in 0..30 {
        ben.ok("write_model", json!({ "path": format!("line {n}.json"), "text": LINE }));
    }
    ben.share(&shared);
    let user = ben.open(Source::Cli);
    for what in ["80 versions to install", "nothing new", "nothing new"] {
        let started = std::time::Instant::now();
        let check = user.library_check().unwrap();
        let made = started.elapsed();
        let found = check.run(&|| false).unwrap();
        println!("{what}: made in {made:.1?}, run in {:.1?}, {} updates", started.elapsed() - made, found.libraries.iter().filter(|library| library.update.is_some()).count());
    }
}
