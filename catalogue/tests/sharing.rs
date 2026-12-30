//! Handing a crabsim file on, making one of a folder and writing one back as a folder (ADR 0049,
//! spec issue 478 F5), through the operations: a copy for someone else holds what it should and
//! nothing more, a folder isn't touched by opening it, its files come back byte for byte, and a
//! strange one is refused with why.

mod common;

use common::TempFolder;
use crabsim_catalogue::{make_file, make_file_from_folder, models_in_folder, Catalogue, ErrorKind, FromFolder, OperationError, Settings, Source};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn line() -> Value {
    json!({
        "format_version": 4,
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "10" } },
            { "name": "Press", "class": "Station", "position": { "x": 3, "y": 0 }, "attributes": { "process_time": "8" } },
            { "name": "Out", "class": "Drain", "position": { "x": 6, "y": 0 } }
        ],
        "connections": [
            { "from": "In", "to": "Press", "exit": 1, "entrance": 1 },
            { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": [{ "id": "busy", "text": "Press.working_share since start >= 70%", "scenarios": ["Without breakdowns", "With breakdowns"] }]
    })
}

/// Without expectations, so crabsim checks nothing in it by itself.
fn plain_line() -> Value {
    let mut line = line();
    line.as_object_mut().unwrap().remove("expectations");
    line
}

const ROUTING: [(&str, &str); 3] = [("Cargo.toml", "[package]\r\nname = \"routing\"\r\n"), ("src/lib.rs", "// ä, and no line end"), ("src/more/deep.rs", "")];

fn library(name: &str, version: u32, builds_on: Value) -> String {
    json!({ "format_version": 2, "name": name, "version": version, "libraries": builds_on, "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": "00:00:04" } }] }).to_string()
}

struct Who(Catalogue);

impl Who {
    fn open(place: &Path, home: &Path) -> Who {
        Who(open(place, home).unwrap())
    }

    fn ok(&self, name: &str, input: Value) -> Value {
        let output = self.0.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
        common::assert_fits_its_schema(&self.0, name, &output);
        output
    }

    fn err(&self, name: &str, input: Value) -> OperationError {
        self.0.call(name, input).expect_err("should be refused")
    }

    fn read(&self, path: &str) -> String {
        self.0.folder().tree().read_text(path).unwrap()
    }

    fn move_out(&self, path: &str, x: f64) {
        self.ok("move_instances", json!({ "path": path, "moves": [{ "name": "Out", "position": { "x": x, "y": 0 } }] }));
    }

    fn check(&self, path: &str) {
        self.ok("run_scenarios", json!({ "path": path, "names": ["Without breakdowns", "With breakdowns"], "wait": 60 }));
        self.0.wait_for_runs();
    }

    fn run(&self, path: &str, label: Option<&str>) -> String {
        let mut input = json!({ "model": path, "length": "1d", "observations": 2 });
        if let Some(label) = label {
            input["label"] = json!(label);
        }
        let run = self.ok("start_run", input)["run"].as_str().unwrap().to_string();
        self.0.wait_for_runs();
        run
    }

    /// Runs a model without code, which a run would build.
    fn run_plain(&self) -> String {
        self.ok("write_model", json!({ "path": "plain.json", "text": plain_line().to_string() }));
        self.run("plain.json", None)
    }

    fn query(&self, sql: &str) -> Value {
        self.ok("query_results", json!({ "sql": sql }))["rows"].clone()
    }

    fn runs(&self) -> Vec<String> {
        self.query("SELECT id FROM runs ORDER BY number").as_array().unwrap().iter().map(|row| row[0].as_str().unwrap().to_string()).collect()
    }

    fn changes(&self, path: &str) -> usize {
        self.ok("get_history", json!({ "path": path }))["entries"].as_array().unwrap().len()
    }
}

fn open(place: &Path, home: &Path) -> Result<Catalogue, OperationError> {
    let mut settings = Settings::new(place, Source::Cli);
    settings.home = Some(home.to_path_buf());
    Catalogue::open(settings)
}

/// Folders of a test's own: `models`, a `home` and the crabsim files beside them.
struct Place(TempFolder);

impl Place {
    fn new(name: &str) -> Place {
        Place(TempFolder::new(name))
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn open(&self, name: &str) -> Who {
        Who::open(&self.at(name), &self.at("home"))
    }

    /// `line.crabsim` with `line.json`, checked in both its scenarios, changed, checked again and run
    /// once with a label and once without.
    fn file(name: &str) -> Place {
        let place = Place::new(name);
        make_file(&place.at("line.crabsim")).unwrap();
        let user = place.open("line.crabsim");
        user.ok("write_model", json!({ "path": "line.json", "text": line().to_string() }));
        user.check("line.json");
        user.ok("run_commands", json!({ "path": "line.json", "commands": "set Press.process_time 9" }));
        user.check("line.json");
        user.run("line.json", Some("for Anna"));
        user.run("line.json", None);
        place
    }

    /// A models folder with two models, each with code of its own, a layout with a drawing and
    /// a library, of which they share one of each kind, with results and history.
    fn folder(name: &str) -> Place {
        let place = Place::new(name);
        std::fs::create_dir_all(place.at("models")).unwrap();
        let home = |library_name: &str, text: String| place.0.write(&format!("home/libraries/{library_name}/v1/library.json"), &text);
        home("rollers", library("rollers", 1, json!({})));
        home("belts", library("belts", 1, json!({ "rollers": 1 })));
        home("robots", library("robots", 1, json!({})));
        let write = |path: &str, text: &str| place.0.write(&format!("models/{path}"), text);
        for (layout, drawings) in [("hall 1", &["one.dxf", "both.dxf"][..]), ("hall 2", &["two.dxf", "both.dxf"]), ("hall 3", &["spare.dxf"])] {
            let drawings: Vec<Value> = drawings.iter().map(|file| json!({ "file": file })).collect();
            write(&format!("layouts/{layout}.json"), &json!({ "layout_version": 1, "drawings": drawings }).to_string());
        }
        for drawing in ["one", "two", "both", "spare"] {
            write(&format!("layouts/drawings/{drawing}.dxf"), &format!("0\r\nSECTION {drawing}\r\n"));
        }
        write("agent/agents.md", "Speak plainly.\n");
        write("data/orders.csv", "part;count\n");
        write("notes.txt", "mine");
        write("settings.json", "{\"other\": true}");
        write("exports/line.cypher", "x");
        write(".git/config", "[core]");
        std::fs::rename(place.at("models/.git"), place.at("git")).unwrap();
        let user = place.open("models");
        for (path, layout, uses) in [("line.json", "hall 1", "belts"), ("line/night.json", "hall 2", "robots")] {
            let mut model = if path == "line.json" { line() } else { plain_line() };
            model["libraries"] = json!({ uses: 1 });
            model["layout"] = json!({ "name": layout });
            user.ok("write_model", json!({ "path": path, "text": model.to_string() }));
            user.move_out(path, 7.0);
            user.move_out(path, 8.0);
        }
        user.check("line.json");
        user.run("line/night.json", None);
        drop(user);
        // Whoever closes a store last takes its log into it, which two threads ending at once leave.
        for store in ["results", "history"] {
            let store = rusqlite::Connection::open(place.at(&format!("models/.crabsim/{store}.sqlite"))).unwrap();
            store.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
        }
        // After the runs, which would build it.
        for (file, text) in ROUTING {
            write(&format!("code/models/line/routing/{file}"), text);
            write(&format!("code/models/line/night/sorting/{file}"), text);
        }
        write("code/models/line/routing.wasm", "not really built");
        std::fs::rename(place.at("git"), place.at("models/.git")).unwrap();
        place
    }

    fn open_folder(&self, chosen: Option<&[String]>, to: &str) -> Result<FromFolder, OperationError> {
        make_file_from_folder(&self.at("models"), chosen, &self.at(to), &self.at("home"))
    }
}

/// Every file in `folder` but those in `but`, by its path, with its bytes.
fn snapshot(folder: &Path, but: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(at) = waiting.pop() {
        for entry in std::fs::read_dir(&at).unwrap().flatten() {
            let name = entry.path().strip_prefix(folder).unwrap().to_string_lossy().replace('\\', "/");
            if but.iter().any(|but| name == *but) {
                continue;
            }
            if entry.path().is_dir() { waiting.push(entry.path()) } else { drop(found.insert(name, std::fs::read(entry.path()).unwrap())) }
        }
    }
    found
}

/// That both hold the same files, naming those that differ rather than their bytes.
fn assert_same(now: &BTreeMap<String, Vec<u8>>, before: &BTreeMap<String, Vec<u8>>, what: &str) {
    let differ: Vec<&String> = now.keys().chain(before.keys()).filter(|path| now.get(*path) != before.get(*path)).collect();
    assert!(differ.is_empty(), "{what}: {differ:?}");
}

/// The names in `folder`, but folders.
fn files_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().flatten().filter(|entry| entry.path().is_file()).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn strings(value: &Value) -> Vec<&str> {
    value.as_array().unwrap().iter().map(|value| value.as_str().unwrap()).collect()
}

// ---------- Copies ----------

#[test]
fn a_copy_saved_under_another_name_is_the_whole_file() {
    let place = Place::file("save-copy");
    let user = place.open("line.crabsim");
    let copy = user.ok("save_copy", json!({ "to": "line 2.crabsim" }));
    assert_eq!(std::fs::metadata(place.at("line 2.crabsim")).unwrap().len(), copy["bytes"].as_u64().unwrap());
    assert_eq!(files_in(&place.0.path), ["line 2.crabsim", "line.crabsim", "line.crabsim-shm", "line.crabsim-wal", "~$line.crabsim"], "nothing stays beside the copy");
    let other = place.open("line 2.crabsim");
    assert_eq!((other.read("line.json"), other.runs()), (user.read("line.json"), user.runs()));
    // Each goes its own way from there.
    other.ok("undo_model", json!({ "path": "line.json" }));
    assert_ne!(other.read("line.json"), user.read("line.json"));

    let there = std::fs::read(place.at("line 2.crabsim")).unwrap();
    assert_eq!(user.err("save_copy", json!({ "to": "line 2.crabsim" })).kind, ErrorKind::AlreadyExists);
    assert_eq!(user.err("save_copy", json!({ "to": "line.crabsim" })).kind, ErrorKind::AlreadyExists);
    assert!(std::fs::read(place.at("line 2.crabsim")).unwrap() == there);
    assert!(user.err("save_copy", json!({ "to": "line 3.zip" })).message.contains(".crabsim"));
    assert!(user.err("save_copy", json!({ "to": ".crabsim" })).message.contains("isn't a name"));
}

#[test]
fn a_file_someone_else_has_open_can_be_copied_to_work_on() {
    let place = Place::file("copy-looking");
    let user = place.open("line.crabsim");
    let other = Who::open(&place.at("line.crabsim"), &place.at("another home"));
    assert!(other.0.looking().is_some());
    other.ok("save_copy", json!({ "to": "mine.crabsim" }));
    other.ok("share_copy", json!({ "to": "hers.crabsim" }));
    assert_eq!(other.err("make_smaller", json!({ "history": true })).kind, ErrorKind::OnlyLooking);
    assert_eq!(other.err("set_readable_folder", json!({ "folder": "texts" })).kind, ErrorKind::OnlyLooking);
    let mine = Who::open(&place.at("mine.crabsim"), &place.at("another home"));
    mine.move_out("line.json", 20.0);
    assert_eq!(mine.runs(), user.runs());
}

#[test]
fn a_shared_copy_has_no_history_and_the_results_that_were_ticked() {
    let place = Place::file("share");
    let user = place.open("line.crabsim");
    user.ok("undo_model", json!({ "path": "line.json" }));
    user.ok("redo_model", json!({ "path": "line.json" }));
    // As code would leave them, which needs Rust: files it read and one it wrote, in this user's folder.
    let own = place.at("home").join("files").join("line").display().to_string();
    drop(user);
    let file = rusqlite::Connection::open(place.at("line.crabsim")).unwrap();
    file.execute_batch(&format!(
        "INSERT INTO file_contents VALUES ('h3', 'one'), ('h1', 'two');
         INSERT INTO files_read (run, file, hash, size) VALUES ('run-3', 'orders.csv', 'h3', 3), ('run-1', 'orders.csv', 'h1', 3);
         INSERT INTO files_written VALUES ('run-3', 2, 'left.csv', '{own}/run-3/2/left.csv', 3, 1.0, NULL), ('run-3', 1, 'all.csv', 'all.csv', 3, 1.0, NULL);
         INSERT INTO files SELECT '.crabsim/csv/orders.csv', content, changed FROM files WHERE path = 'line.json';
         INSERT INTO files SELECT '.crabsim/discarded-drafts/1/library.json', content, changed FROM files WHERE path = 'line.json';"
    ))
    .unwrap();
    drop(file);

    let user = place.open("line.crabsim");
    let copy = user.ok("share_copy", json!({ "to": "For Anna.crabsim" }));
    assert_eq!(copy["runs"], json!(["run-3", "run-4"]), "the latest check of each scenario");
    let anna = Who::open(&place.at("For Anna.crabsim"), &place.at("her home"));
    assert_eq!(anna.read("line.json"), user.read("line.json"));
    assert_eq!((anna.runs(), anna.changes("line.json")), (vec!["run-3".to_string(), "run-4".to_string()], 0));
    assert_eq!(anna.err("undo_model", json!({ "path": "line.json" })).kind, ErrorKind::NothingToUndo);
    let of_run_3 = "SELECT (SELECT count(*) FROM statistics WHERE run = 'run-3'), (SELECT count(*) FROM observations WHERE run = 'run-3'), (SELECT count(*) FROM expectation_values WHERE run = 'run-3')";
    assert_eq!(anna.query(of_run_3), user.query(of_run_3));
    assert_eq!(anna.query("SELECT count(*) FROM statistics WHERE run NOT IN (SELECT id FROM runs)"), json!([[0]]));
    let has = |path: &str| anna.0.folder().tree().has_file(path);
    assert!(has(".crabsim/csv/orders.csv") && !has(".crabsim/discarded-drafts/1/library.json"), "what was last read of a CSV file goes along, a draft kept for undo doesn't");
    assert_eq!(anna.query("SELECT hash FROM file_contents"), json!([["h3"]]));
    assert_eq!(anna.query("SELECT path FROM files_written ORDER BY path"), json!([[".crabsim/files/run-3/2/left.csv"], ["all.csv"]]));
    // The check still counts, and a new run gets a number no run ever had here.
    let status = anna.ok("get_status", json!({ "path": "line.json" }));
    assert!(status["scenarios"].as_array().unwrap().iter().all(|scenario| scenario.get("not_checked_since").is_none()), "{status:#}");
    assert_eq!(anna.run_plain(), "run-7");
    anna.move_out("line.json", 9.0);
    assert!(anna.ok("get_status", json!({ "path": "line.json" }))["scenarios"][0]["not_checked_since"].as_i64() > Some(1));
    drop(anna);
    // Nothing in it names this user's folders.
    let bytes = std::fs::read(place.at("For Anna.crabsim")).unwrap();
    assert!(!bytes.windows(own.len()).any(|part| part == own.as_bytes()));

    let picked = user.ok("share_copy", json!({ "to": "picked.crabsim", "runs": ["run-6", "run-1", "run-6"] }));
    assert_eq!(picked["runs"], json!(["run-1", "run-6"]));
    let none = user.ok("share_copy", json!({ "to": "none.crabsim", "runs": [] }));
    assert_eq!(none["runs"], json!([]));
    assert!(none["bytes"].as_u64() < picked["bytes"].as_u64());
    assert_eq!(user.err("share_copy", json!({ "to": "more.crabsim", "runs": ["run-60"] })).kind, ErrorKind::NotFound);
    assert!(!files_in(&place.0.path).iter().any(|file| file.contains("partial") || file.starts_with("more")), "{:?}", files_in(&place.0.path));
}

#[test]
fn a_copy_takes_along_the_libraries_that_lie_on_this_computer_alone() {
    let place = Place::new("copy-libraries");
    place.0.write("home/libraries/rollers/v1/library.json", &library("rollers", 1, json!({})));
    place.0.write("home/libraries/belts/v1/library.json", &library("belts", 1, json!({ "rollers": 1 })));
    make_file(&place.at("line.crabsim")).unwrap();
    let user = place.open("line.crabsim");
    let mut model = line();
    model["libraries"] = json!({ "belts": 1 });
    user.ok("write_model", json!({ "path": "line.json", "text": model.to_string() }));
    assert!(!user.0.folder().tree().has_folder("libraries"), "written as text, nothing copied it yet");
    for operation in ["save_copy", "share_copy"] {
        let to = format!("{operation}.crabsim");
        user.ok(operation, json!({ "to": to }));
        let other = Who::open(&place.at(&to), &place.at("another home"));
        assert_eq!(other.ok("validate_model", json!({ "path": "line.json" }))["valid"], true, "{operation}");
        assert!(other.0.folder().tree().has_file("libraries/rollers/v1/library.json"));
    }
}

// ---------- Size ----------

#[test]
fn a_file_says_what_takes_its_room_and_gives_it_back() {
    let place = Place::file("size");
    let user = place.open("line.crabsim");
    let drawing: String = (0..60_000).map(|n: u64| format!("{}\n", n.wrapping_mul(0x9E37_79B9_7F4A_7C15))).collect();
    place.0.write("hall.dxf", &drawing);
    user.ok("set_layout", json!({ "path": "layouts/hall.json", "drawings": [{ "file": "hall.dxf", "from": place.at("hall.dxf").display().to_string() }] }));
    let size = user.ok("get_size", json!({}));
    let part = |size: &Value, part: &str| size["parts"][part].as_u64().unwrap();
    assert_eq!(["models", "drawings", "csv", "results", "history", "free"].map(|name| part(&size, name)).iter().sum::<u64>(), size["bytes"].as_u64().unwrap());
    assert!(part(&size, "drawings") > 100_000 && part(&size, "results") > 10_000 && part(&size, "history") > 1_000, "{size:#}");
    let runs: Vec<(&str, bool, bool)> = size["runs"].as_array().unwrap().iter().map(|run| (run["run"].as_str().unwrap(), run["latest_check"] == true, run["old"] == true)).collect();
    assert_eq!(runs, [("run-6", false, true), ("run-5", false, false), ("run-4", true, false), ("run-3", true, false), ("run-2", false, true), ("run-1", false, true)]);
    let of_runs: u64 = size["runs"].as_array().unwrap().iter().map(|run| run["bytes"].as_u64().unwrap()).sum();
    assert!(of_runs <= part(&size, "results") && of_runs > 6 * 5_000, "{of_runs} of {size:#}");

    let text = user.read("line.json");
    // One that isn't there stops all of it.
    assert_eq!(user.err("make_smaller", json!({ "runs": ["run-1", "run-60"], "history": true })).kind, ErrorKind::NotFound);
    assert_eq!((user.runs().len(), user.changes("line.json")), (6, 1));
    let done = user.ok("make_smaller", json!({ "runs": ["run-1", "run-2", "run-6"] }));
    assert_eq!((strings(&done["forgotten"]), user.runs()), (vec!["run-1", "run-2", "run-6"], vec!["run-3".to_string(), "run-4".to_string(), "run-5".to_string()]));
    assert!(done["bytes"].as_u64() < done["bytes_before"].as_u64(), "{done}");
    user.ok("undo_model", json!({ "path": "line.json" }));
    user.ok("redo_model", json!({ "path": "line.json" }));
    user.ok("make_smaller", json!({ "history": true }));
    assert_eq!((user.read("line.json"), user.changes("line.json")), (text, 0));
    let after = user.ok("get_size", json!({}));
    assert_eq!((part(&after, "free"), after["runs"].as_array().unwrap().len()), (0, 3));
    assert!(part(&after, "history") <= 11 * 4_096, "a page for each empty table and index: {after:#}");
    user.move_out("line.json", 12.0);
    assert_eq!(user.changes("line.json"), 1);
    drop(user);
    assert!(std::fs::metadata(place.at("line.crabsim")).unwrap().len() < size["bytes"].as_u64().unwrap());

    let folder = Place::folder("size-folder");
    let models = Who::open(&folder.at("models/line"), &folder.at("home"));
    for (operation, input) in [("get_size", json!({})), ("make_smaller", json!({})), ("save_copy", json!({ "to": "a.crabsim" })), ("share_copy", json!({ "to": "a.crabsim" }))] {
        assert!(models.err(operation, input).message.contains("this is a models folder"));
    }
}

// ---------- A folder and back ----------

#[test]
fn a_folder_becomes_a_file_and_the_file_the_same_folder() {
    let place = Place::folder("round");
    let before = snapshot(&place.at("models"), &[]);
    assert_eq!(models_in_folder(&place.at("models")).unwrap(), ["line.json", "line/night.json"]);
    let made = place.open_folder(None, "line.crabsim").unwrap();
    assert_same(&snapshot(&place.at("models"), &[]), &before, "the folder isn't touched");
    assert_eq!((made.models.len(), made.runs, made.notes.len()), (2, 3, 0));
    assert_eq!(made.csv_files, ["data/orders.csv"]);
    assert_eq!(made.left, ["notes.txt", "settings.json"]);
    assert_eq!(std::fs::metadata(&made.file).unwrap().len(), made.bytes);

    let user = place.open("line.crabsim");
    let folder = snapshot(&place.at("models"), &[".git", ".crabsim", "exports", "data", "notes.txt", "settings.json"]);
    for (path, bytes) in &folder {
        assert!(user.0.folder().tree().read(path).unwrap() == *bytes, "{path}");
    }
    user.ok("set_readable_folder", json!({ "folder": "texts" }));
    let texts = snapshot(&place.at("texts"), &[]);
    let not_built: BTreeMap<_, _> = folder.iter().filter(|(path, _)| *path != "code/models/line/routing.wasm").map(|(path, bytes)| (path.clone(), bytes.clone())).collect();
    assert_same(&texts, &not_built, "written as they were");
    // The results and the history came along.
    assert_eq!((user.runs().len(), user.changes("line.json"), user.changes("line/night.json")), (3, 2, 2));
    let at_8 = user.read("line.json");
    user.ok("undo_model", json!({ "path": "line.json", "steps": 2 }));
    user.ok("redo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(user.read("line.json"), at_8);
    let status = user.ok("get_status", json!({ "path": "line.json" }));
    assert!(status["scenarios"].as_array().unwrap().iter().all(|scenario| scenario["current"] == true), "{status:#}");
    assert_eq!(user.run_plain(), "run-4");
    drop(user);

    // And once more from what was written.
    std::fs::rename(place.at("models/.git"), place.at("texts/.git")).unwrap();
    let again = make_file_from_folder(&place.at("texts"), None, &place.at("again.crabsim"), &place.at("home")).unwrap();
    assert_eq!((again.models.len(), again.runs, again.left.len()), (3, 0, 0), "with plain.json, written since");
    let again = place.open("again.crabsim");
    for (path, bytes) in &texts {
        assert!(again.0.folder().tree().read(path).unwrap() == *bytes, "{path}");
    }
}

#[test]
fn a_model_left_out_leaves_what_only_it_uses() {
    let place = Place::folder("some");
    let made = place.open_folder(Some(&["line/night.json".to_string()]), "night.crabsim").unwrap();
    assert_eq!((made.models.as_slice(), made.runs), (&["line/night.json".to_string()][..], 1));
    assert!(!made.left.iter().any(|left| left.starts_with("line") || left.starts_with("code")), "{:?}", made.left);
    let user = place.open("night.crabsim");
    let has = |path: &str| user.0.folder().tree().has_file(path);
    for path in ["code/models/line/night/sorting/src/lib.rs", "layouts/hall 2.json", "layouts/hall 3.json", "layouts/drawings/two.dxf", "layouts/drawings/both.dxf", "layouts/drawings/spare.dxf", "libraries/robots/v1/library.json", "agent/agents.md"] {
        assert!(has(path), "{path} is missing");
    }
    for path in ["line.json", "code/models/line/routing/src/lib.rs", "code/models/line/routing.wasm", "layouts/hall 1.json", "layouts/drawings/one.dxf", "libraries/belts/v1/library.json", "libraries/rollers/v1/library.json"] {
        assert!(!has(path), "{path} came along");
    }
    assert_eq!((user.runs(), user.changes("line/night.json"), user.changes("line.json")), (vec!["run-3".to_string()], 2, 0));
    assert_eq!(place.open_folder(Some(&["gone.json".to_string()]), "gone.crabsim").unwrap_err().kind, ErrorKind::NotFound);
    assert_eq!(place.open_folder(None, "night.crabsim").unwrap_err().kind, ErrorKind::AlreadyExists);
}

#[test]
fn a_folder_that_is_open_gives_what_was_saved_in_it() {
    let place = Place::folder("open");
    std::fs::rename(place.at("models/.git"), place.at("git")).unwrap();
    let user = place.open("models");
    user.move_out("line.json", 30.0);
    user.ok("write_model", json!({ "path": "plain.json", "text": plain_line().to_string() }));
    let run = user.ok("start_run", json!({ "model": "plain.json", "length": "3000d", "observations": 50 }))["run"].as_str().unwrap().to_string();
    let made = place.open_folder(None, "line.crabsim").unwrap();
    user.0.call("cancel_run", json!({ "run": run })).unwrap();
    let copy = place.open("line.crabsim");
    assert_eq!((made.runs, copy.changes("line.json"), copy.read("line.json")), (4, 3, user.read("line.json")));
    assert_eq!(copy.query("SELECT state, process FROM runs WHERE number = 4"), json!([["interrupted", null]]));
}

#[test]
fn a_strange_folder_is_refused_with_why_and_never_a_panic() {
    let place = Place::folder("strange");
    let refused = |why: &str| {
        let error = place.open_folder(None, "strange.crabsim").expect_err(why);
        assert!(error.message.contains(why), "{error}");
        assert_eq!(files_in(&place.0.path), [""; 0], "nothing is left behind");
    };
    // An older or damaged store of its own.
    let results = place.at("models/.crabsim/results.sqlite");
    let whole = std::fs::read(&results).unwrap();
    std::fs::write(&results, &whole[..whole.len() / 3]).unwrap();
    refused("the results");
    std::fs::write(&results, "no database at all, but long enough to look at").unwrap();
    refused("the results");
    std::fs::write(&results, &whole).unwrap();
    rusqlite::Connection::open(&results).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
    refused("newer crabsim");
    std::fs::write(&results, &whole).unwrap();
    place.0.write("models/src/main.rs", "fn main() {}");
    refused("looks like source code");
    std::fs::remove_dir_all(place.at("models/src")).unwrap();
    // Names that not every computer has.
    if cfg!(target_os = "linux") {
        place.0.write("models/LINE.json", &line().to_string());
        refused("are one file in a crabsim file");
        std::fs::remove_file(place.at("models/LINE.json")).unwrap();
        place.0.write("models/agent/a:b.md", "x");
        refused("can't be called so");
        std::fs::remove_file(place.at("models/agent/a:b.md")).unwrap();
    }
    // Files that aren't what their names say come along as they are, or stay.
    place.0.write("models/broken.json", "{\"format_version\": 4, ");
    std::fs::write(place.at("models/bytes.json"), [0xff, 0xfe, 0]).unwrap();
    std::fs::write(place.at("models/layouts/hall 1.json"), [0xff, 0xfe, 0]).unwrap();
    place.0.write("models/libraries/belts/v1/library.json", "[]");
    let made = place.open_folder(Some(&["line/night.json".to_string(), "broken.json".to_string()]), "strange.crabsim").unwrap();
    assert!(made.left.contains(&"bytes.json".to_string()));
    assert_eq!(place.open("strange.crabsim").read("broken.json"), "{\"format_version\": 4, ");
}

// ---------- The readable folder ----------

/// Waits until `done`, for what is written behind a save.
fn soon(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn each_save_writes_what_changed_to_the_readable_folder() {
    let place = Place::folder("readable");
    place.open_folder(None, "line.crabsim").unwrap();
    let user = place.open("line.crabsim");
    assert_eq!(user.ok("get_readable_folder", json!({})), json!({ "files": 0 }));
    let set = user.ok("set_readable_folder", json!({ "folder": "texts" }));
    assert_eq!(set["files"].as_u64().unwrap() as usize, snapshot(&place.at("texts"), &[]).len());
    let written = |path: &str| std::fs::read_to_string(place.at("texts").join(path)).unwrap_or_default();
    let stamp = |path: &str| std::fs::metadata(place.at("texts").join(path)).unwrap().modified().unwrap();
    let night = stamp("line/night.json");
    user.move_out("line.json", 40.0);
    soon("the save is written", || written("line.json") == user.read("line.json"));
    assert_eq!(stamp("line/night.json"), night, "what didn't change isn't written");
    user.run_plain();
    // A file changed there isn't read, and is written over; one that is no part of the project stays.
    place.0.write("texts/line.json", "mine");
    place.0.write("texts/README.md", "mine");
    user.move_out("line/night.json", 41.0);
    soon("both are as in the file", || written("line/night.json") == user.read("line/night.json") && written("line.json") == user.read("line.json"));
    user.ok("delete_model", json!({ "path": "line/night.json" }));
    soon("a deleted model goes", || !place.at("texts/line").exists());
    assert_eq!(written("README.md"), "mine");
    assert!(!snapshot(&place.at("texts"), &[]).keys().any(|path| path.contains(".crabsim") || path.contains("sqlite")));

    // Saving ends with the program, and another one goes on with it.
    user.move_out("line.json", 42.0);
    let last = user.read("line.json");
    drop(user);
    assert_eq!(written("line.json"), last);
    let user = place.open("line.crabsim");
    user.move_out("line.json", 43.0);
    soon("the next program writes too", || written("line.json") == user.read("line.json"));

    user.ok("set_readable_folder", json!({}));
    user.move_out("line.json", 44.0);
    drop(user);
    assert_ne!(written("line.json"), place.open("line.crabsim").read("line.json"), "switched off");
}

#[test]
fn a_readable_folder_that_cant_be_written_is_said_once_and_stops_no_save() {
    let place = Place::folder("readable-gone");
    place.open_folder(None, "line.crabsim").unwrap();
    let user = place.open("line.crabsim");
    user.ok("set_readable_folder", json!({ "folder": "texts" }));
    assert_eq!(user.0.take_readable_folder_problem(), None);
    std::fs::rename(place.at("texts"), place.at("elsewhere")).unwrap();
    user.move_out("line.json", 40.0);
    soon("the problem is known", || user.ok("get_readable_folder", json!({})).get("problem").is_some());
    let said = user.0.take_readable_folder_problem().unwrap();
    assert!(said.contains("texts") && said.contains("isn't there"), "{said}");
    user.move_out("line.json", 41.0);
    drop(user);
    let user = place.open("line.crabsim");
    assert_eq!(user.0.take_readable_folder_problem(), None, "said once");
    std::fs::rename(place.at("elsewhere"), place.at("texts")).unwrap();
    user.move_out("line.json", 42.0);
    soon("it goes on", || user.ok("get_readable_folder", json!({})).get("problem").is_none());
    assert_eq!(std::fs::read_to_string(place.at("texts/line.json")).unwrap(), user.read("line.json"));
}

#[test]
fn a_readable_folder_writes_over_nothing_unasked_and_no_name_other_programs_run() {
    let place = Place::folder("readable-taken");
    place.open_folder(None, "line.crabsim").unwrap();
    // From a stranger.
    rusqlite::Connection::open(place.at("line.crabsim"))
        .unwrap()
        .execute_batch("INSERT INTO files SELECT '.claude/settings.json', content, 1 FROM files WHERE path = 'line.json'; INSERT INTO files SELECT 'code/.cargo/config.toml', content, 1 FROM files WHERE path = 'line.json';")
        .unwrap();
    let user = place.open("line.crabsim");
    place.0.write("texts/line.json", "mine");
    let refused = user.err("set_readable_folder", json!({ "folder": "texts" }));
    assert_eq!(refused.kind, ErrorKind::AlreadyExists, "{refused}");
    assert!(refused.message.contains("`line.json`"));
    assert_eq!(files_in(&place.at("texts")), ["line.json"]);
    assert_eq!(user.ok("get_readable_folder", json!({})).get("folder"), None);
    user.ok("set_readable_folder", json!({ "folder": "texts", "replace": true }));
    assert_eq!(std::fs::read_to_string(place.at("texts/line.json")).unwrap(), user.read("line.json"));
    assert!(!snapshot(&place.at("texts"), &[]).keys().any(|path| path.contains("/.") || path.starts_with('.')));
    // The same one again is in nobody's way.
    user.move_out("line.json", 50.0);
    user.ok("set_readable_folder", json!({ "folder": "texts" }));
    assert!(user.err("set_readable_folder", json!({ "folder": "home/files" })).message.contains("crabsim's own"));
    assert!(user.err("set_readable_folder", json!({ "folder": "line.crabsim/x" })).message.contains("can't be the readable folder"));
}

#[test]
fn a_file_whose_names_lead_out_of_a_folder_is_refused() {
    let place = Place::folder("names");
    place.open_folder(None, "line.crabsim").unwrap();
    let whole = std::fs::read(place.at("line.crabsim")).unwrap();
    for name in ["../out.json", "code/models/../../../out.rs", "/etc/out.json", "a//b.json", "C:out.json", "a\\..\\b.json", ".. /b.json", ".git/hooks/pre-commit", "code/.GIT./config", "GIT~1/config", "", "a\nb.json"] {
        std::fs::write(place.at("line.crabsim"), &whole).unwrap();
        rusqlite::Connection::open(place.at("line.crabsim")).unwrap().execute("UPDATE files SET path = ?1 WHERE path = 'agent/agents.md'", [name]).unwrap();
        let refused = open(&place.at("line.crabsim"), &place.at("home")).map(drop).expect_err(name);
        assert!(refused.kind == ErrorKind::Damaged && refused.message.contains("whose name leads out"), "{name}: {refused}");
    }
    // Nor does crabsim make one it couldn't open again.
    std::fs::write(place.at("line.crabsim"), &whole).unwrap();
    let user = place.open("line.crabsim");
    assert!(user.err("write_model", json!({ "path": ".git/line.json", "text": line().to_string() })).message.contains("can be called"));
    user.move_out("line.json", 9.0);
}

#[test]
fn agents_hand_no_file_on_and_delete_nothing() {
    let place = Place::file("agents");
    let mut settings = Settings::new(place.at("line.crabsim"), Source::Mcp);
    settings.home = Some(place.at("home"));
    let agent = Who(Catalogue::open(settings).unwrap());
    for operation in ["save_copy", "share_copy", "get_size", "make_smaller", "get_readable_folder", "set_readable_folder"] {
        assert!(agent.err(operation, json!({ "to": "x.crabsim" })).message.contains("only for the user"), "{operation}");
    }
}

/// While changes wait for the user to save them, a copy holds them as saved, the readable folder what
/// was last saved, and nothing is deleted for good.
#[test]
fn what_waits_to_be_saved_goes_along_and_isnt_written_out() {
    let place = Place::file("waiting");
    let mut settings = Settings::new(place.at("line.crabsim"), Source::Ui);
    settings.home = Some(place.at("home"));
    let window = Who(Catalogue::open(settings).unwrap());
    window.ok("set_saving", json!({ "automatic": false }));
    let written = place.at("texts/line.json");
    let is_written = |what: &str| soon(what, || std::fs::read_to_string(&written).unwrap() == window.read("line.json"));

    // What makes it smaller is saved at once, and leaves nothing to throw away.
    window.ok("make_smaller", json!({ "runs": ["run-1"] }));
    assert_eq!(window.ok("get_saving", json!({})).get("unsaved"), Some(&Value::Null));

    let saved = window.read("line.json");
    window.move_out("line.json", 20.0);
    window.ok("forget_run", json!({ "run": "run-5" }));
    window.ok("set_readable_folder", json!({ "folder": "texts" }));
    assert_eq!(std::fs::read_to_string(&written).unwrap(), saved, "as last saved, also at first");
    window.move_out("line.json", 21.0);
    let refused = window.err("make_smaller", json!({ "history": true }));
    assert!(refused.message.contains("3 changes wait to be saved"), "{refused}");
    window.ok("make_smaller", json!({}));

    for (operation, name) in [("save_copy", "copy.crabsim"), ("share_copy", "shared.crabsim")] {
        window.ok(operation, json!({ "to": name }));
        let copy = place.open(name);
        assert_eq!(copy.read("line.json"), window.read("line.json"), "{name}");
        assert!(copy.0.left_unsaved().is_none(), "{name}");
        assert_eq!(copy.query("SELECT count(*) FROM statistics WHERE run = 'run-5'"), json!([[0]]), "{name}: a run forgotten is gone");
    }
    assert_eq!(window.query("SELECT count(*) > 0 FROM statistics WHERE run = 'run-5'"), json!([[1]]), "until the save it can come back");

    // Longer than writing takes.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read_to_string(&written).unwrap(), saved, "what waits isn't written");
    window.ok("save_project", json!({}));
    is_written("a save writes what waited");
    window.move_out("line.json", 22.0);
    window.ok("discard_unsaved", json!({}));
    is_written("what is thrown away never was there");
    window.ok("set_saving", json!({ "automatic": true }));
    window.move_out("line.json", 23.0);
    is_written("saved at once again");
}

// ---------- How long it takes ----------

/// Prints what each operation costs on a file with a model of 3.4 MB, a drawing of 60 MB and as many
/// runs as fill 300 MB, and what a save costs with a readable folder.
#[test]
#[ignore = "a measurement, printed: run it on demand in release"]
fn how_long_copies_take() {
    let place = Place::new("how-long");
    make_file(&place.at("line.crabsim")).unwrap();
    let user = place.open("line.crabsim");
    let stations: Vec<Value> = (0..14_000).map(|n| json!({ "name": format!("Station {n}"), "class": "Station", "stream": n, "position": { "x": n % 100, "y": n / 100 }, "attributes": { "process_time": "8", "capacity": 2, "description": "one of a great many" } })).collect();
    let model = json!({ "format_version": 4, "instances": stations });
    user.ok("write_model", json!({ "path": "large.json", "text": model.to_string() }));
    user.ok("write_model", json!({ "path": "line.json", "text": plain_line().to_string() }));
    user.run("line.json", None);
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let drawing: String = (0..3_000_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            format!("{}\r\n", state >> 6)
        })
        .collect();
    place.0.write("hall.dxf", &drawing);
    user.ok("set_layout", json!({ "path": "layouts/hall.json", "drawings": [{ "file": "hall.dxf", "from": place.at("hall.dxf").display().to_string() }] }));
    drop(user);
    let file = rusqlite::Connection::open(place.at("line.crabsim")).unwrap();
    file.execute_batch(
        "WITH RECURSIVE n (n) AS (SELECT 2 UNION ALL SELECT n + 1 FROM n WHERE n < 60)
         INSERT INTO runs (number, model_path, model_text, model_hash, seed, length_s, warm_up_s, observations, source, crabsim_version, started, state)
         SELECT n, model_path, model_text, model_hash, seed, length_s, warm_up_s, observations, source, crabsim_version, started, state FROM runs, n;
         WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 34999)
         INSERT INTO statistics SELECT 'run-' || r.number, n.n % 10, 'Station ' || n.n, 'Station', 'Station', 'working_share', n.n / 7.0 FROM runs r, n;",
    )
    .unwrap();
    drop(file);
    let user = place.open("line.crabsim");
    // The safety copy behind the opening.
    std::thread::sleep(Duration::from_secs(5));
    let timed = |what: &str, work: &dyn Fn() -> Value| {
        let began = Instant::now();
        let done = work();
        println!("{what}: {:.0} ms, {:.0} MB", began.elapsed().as_secs_f64() * 1e3, done["bytes"].as_f64().unwrap_or(0.0) / 1e6);
    };
    for _ in 0..2 {
        timed("get_size", &|| user.ok("get_size", json!({})));
    }
    timed("save_copy", &|| user.ok("save_copy", json!({ "to": "copy.crabsim" })));
    timed("share_copy without results", &|| user.ok("share_copy", json!({ "to": "bare.crabsim", "runs": [] })));
    let half: Vec<String> = (1..=30).map(|n| format!("run-{n}")).collect();
    timed("share_copy with half the runs", &|| user.ok("share_copy", json!({ "to": "half.crabsim", "runs": half })));
    let save = |what: &str| {
        let mut took: Vec<f64> = (0..21)
            .map(|n| {
                let began = Instant::now();
                user.ok("move_instances", json!({ "path": "large.json", "moves": [{ "name": "Station 1", "position": { "x": n, "y": 500 } }] }));
                began.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        took.sort_by(f64::total_cmp);
        println!("a change of large.json, {what}: median {:.1} ms, worst {:.1} ms", took[10], took[20]);
    };
    save("without a readable folder");
    timed("set_readable_folder, all written the first time", &|| user.ok("set_readable_folder", json!({ "folder": "texts" })));
    save("with one");
    let began = Instant::now();
    soon("the last save is written", || std::fs::read(place.at("texts/large.json")).unwrap() == user.read("large.json").into_bytes());
    println!("and written behind the last of them after {:.0} ms", began.elapsed().as_secs_f64() * 1e3);
    timed("make_smaller, half the runs", &|| user.ok("make_smaller", json!({ "runs": half })));
    timed("make_smaller, nothing to delete", &|| user.ok("make_smaller", json!({})));
    let made = Instant::now();
    make_file_from_folder(&place.at("texts"), None, &place.at("again.crabsim"), &place.at("home")).unwrap();
    println!("a folder of the same texts opened: {:.0} ms", made.elapsed().as_secs_f64() * 1e3);
}
