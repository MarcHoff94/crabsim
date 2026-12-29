//! CSV files that user code reads and writes in runs (ADR 0047, spec issue 447's F4), through the
//! catalogue: what a stored run keeps of them, where written ones go, and a scenario's check outdated
//! by a file that changed since.

mod common;

use common::Setup;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

const THREE_FRAMES: &str = "Product,Count,Start\nFrame,3,\n";

/// In -> Mill -> Out, whose Source works off Orders, read from orders.csv before Init, and whose Drain
/// writes each MU into left.csv, one row of a random number for each, with an agreed expectation.
fn milling(name: &str) -> Setup {
    static MODULE: OnceLock<Vec<u8>> = OnceLock::new();
    let module = MODULE.get_or_init(|| std::fs::read(crabsim_code::testing::build(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/modules/orders"), "orders")).unwrap());
    let setup = Setup::new(name);
    std::fs::create_dir_all(setup.folder.join("code")).unwrap();
    std::fs::write(setup.folder.join("code/orders.wasm"), module).unwrap();
    let text = json!({
        "format_version": 5,
        "classes": [{ "name": "Frame", "parent": "MU" }, { "name": "Door", "parent": "MU" }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60", "orders": "Orders" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 30s"], "default": "20" } } },
            { "name": "Out", "class": "Drain", "attributes": { "on_entry": { "code": { "function": "orders.write", "with": { "done": "Done", "file": "left.csv" } } } } },
            { "name": "Orders", "class": "Order list", "attributes": { "rows": [["Frame", 1, null]], "csv_file": "orders.csv" } },
            { "name": "Done", "class": "Table", "attributes": { "columns": [{ "name": "Number", "type": "Int" }, { "name": "Chance", "type": "Float" }] } }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }],
        "hooks": { "before_init": { "code": { "function": "orders.read", "with": { "orders": "Orders", "file": "" } } } },
        "scenarios": [{ "name": "Day", "length": "8h", "observations": 1, "runs_by_itself": false }],
        "expectations": [{ "id": "e1", "text": "Out.mus_in since start >= 3", "scenarios": ["Day"] }]
    });
    setup.folder.write("line.json", &text.to_string());
    setup.ok("adopt_model", json!({ "path": "line.json" }));
    setup.folder.write("orders.csv", THREE_FRAMES);
    setup
}

fn run(setup: &Setup, more: Value) -> String {
    let mut asked = json!({ "model": "line.json", "length": "8h", "observations": 1 });
    asked.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let run = setup.start(asked);
    assert_eq!(setup.finished(&run)["state"], "done");
    run
}

fn set(setup: &Setup, name: &str, attribute: &str, value: Value) {
    setup.ok("set_instance_values", json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] }));
}

fn left(setup: &Setup) -> bool {
    setup.folder.join("left.csv").exists()
}

fn stored(setup: &Setup, sql: &str) -> Value {
    setup.ok("query_results", json!({ "sql": sql }))["rows"].clone()
}

/// Gives the file another time, as saving it again does.
fn touch(setup: &Setup, file: &str, seconds: u64) {
    std::fs::File::options().write(true).open(setup.folder.join(file)).unwrap().set_modified(SystemTime::now() + Duration::from_secs(seconds)).unwrap();
}

#[test]
fn an_experiments_observations_share_what_is_read_and_write_files_of_their_own() {
    let setup = milling("files-experiment");
    let id = run(&setup, json!({ "observations": 4 }));
    assert_eq!(stored(&setup, &format!("SELECT value FROM statistics WHERE run = '{id}' AND object = 'Out' AND statistic = 'mus_in'")), json!([[3.0], [3.0], [3.0], [3.0]]), "the file's orders");
    assert!(!left(&setup), "the real file is an experiment's only with `always`");
    let written: Vec<String> = (1..=4).map(|k| setup.folder.read(&format!(".crabsim/files/{id}/{k}/left.csv"))).collect();
    assert!(written.iter().all(|text| text.starts_with("\u{feff}Number,Chance\r\n1,") && text.lines().count() == 4), "{written:?}");
    assert!((1..4).all(|k| written[k] != written[0]), "each its own: {written:?}");

    let results = setup.ok("run_results", json!({ "run": id }));
    assert_eq!(results["files_read"], json!([{ "file": "orders.csv", "changed_since": false }]));
    assert_eq!(results["files_written"], json!([{ "file": "left.csv", "observations": 4 }]));
    let folder = results["files_folder"].as_str().unwrap();
    assert!(Path::new(folder).join("4/left.csv").is_file(), "{folder}");
    assert_eq!(results.get("more_files"), None);

    // The content is kept once, whoever read it, and an experiment's variants write beside it.
    let base = run(&setup, json!({ "observations": 2, "variants": [{ "label": "slow", "commands": "set Mill.process_time 50s" }] }));
    let variant = stored(&setup, &format!("SELECT id FROM runs WHERE experiment = '{base}' AND id != '{base}'"))[0][0].as_str().unwrap().to_string();
    setup.catalogue.wait_for_runs();
    assert_eq!(stored(&setup, "SELECT count(*), max(length(content)) FROM file_contents"), json!([[1, THREE_FRAMES.len()]]));
    let content = "SELECT content, CAST(content AS TEXT) FROM file_contents";
    assert_eq!(stored(&setup, content), json!([[format!("{} bytes, read with CAST(… AS TEXT)", THREE_FRAMES.len()), THREE_FRAMES]]));
    assert_eq!(stored(&setup, &format!("SELECT observation, path FROM files_written WHERE run = '{variant}' ORDER BY observation")), json!([[1, format!(".crabsim/files/{variant}/1/left.csv")], [2, format!(".crabsim/files/{variant}/2/left.csv")]]));

    // It goes with the last run that read it, and so do the files.
    for (forgotten, contents) in [(&id, 1), (&base, 1), (&variant, 0)] {
        setup.ok("forget_run", json!({ "run": forgotten }));
        assert_eq!(stored(&setup, "SELECT count(*) FROM file_contents"), json!([[contents]]), "{forgotten}");
        assert!(!setup.folder.join(&format!(".crabsim/files/{forgotten}")).exists());
    }
    assert_eq!(stored(&setup, "SELECT (SELECT count(*) FROM files_read), (SELECT count(*) FROM files_written)"), json!([[0, 0]]));
}

#[test]
fn csv_writes_says_where_an_experiments_files_go() {
    let setup = milling("files-writes");
    set(&setup, "Done", "csv_writes", json!("always"));
    let base = run(&setup, json!({ "observations": 3, "variants": [{ "label": "slow", "commands": "set Mill.process_time 50s" }] }));
    setup.catalogue.wait_for_runs();
    let paths = |run: &str| stored(&setup, &format!("SELECT observation, path FROM files_written WHERE run = '{run}' ORDER BY observation"));
    assert_eq!(paths(&base), json!([[1, "left.csv"], [2, format!(".crabsim/files/{base}/2/left.csv")], [3, format!(".crabsim/files/{base}/3/left.csv")]]));
    assert_eq!(setup.ok("run_results", json!({ "run": base }))["files_written"], json!([{ "file": "left.csv", "observations": 2, "itself": true }]));
    let variant = stored(&setup, &format!("SELECT id FROM runs WHERE experiment = '{base}' AND id != '{base}'"))[0][0].as_str().unwrap().to_string();
    assert_eq!(paths(&variant).as_array().unwrap().len(), 3);
    assert!(paths(&variant).as_array().unwrap().iter().all(|row| row[1].as_str().unwrap().starts_with(".crabsim/")));
    assert!(left(&setup));

    std::fs::remove_file(setup.folder.join("left.csv")).unwrap();
    set(&setup, "Done", "csv_writes", json!("never"));
    let none = run(&setup, json!({ "observations": 2 }));
    assert_eq!((paths(&none), left(&setup)), (json!([]), false));
    let results = setup.ok("run_results", json!({ "run": none }));
    assert_eq!((results.get("files_written"), results.get("files_folder")), (None, None));

    // What can't be written fails no run, and is told beside its files.
    set(&setup, "Done", "csv_writes", json!("always"));
    std::fs::create_dir(setup.folder.join("left.csv")).unwrap();
    let failed = run(&setup, json!({ "observations": 2 }));
    let written = setup.ok("run_results", json!({ "run": failed }))["files_written"][0].clone();
    assert_eq!((&written["observations"], &written["failed"][0]["observation"], written.get("itself")), (&json!(1), &json!(1), None));
    assert!(written["failed"][0]["why"].as_str().unwrap().contains("can't be written"), "{written}");
    let there: Vec<_> = std::fs::read_dir(&setup.folder.path).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).filter(|name| name.contains("tmp")).collect();
    assert_eq!(there, Vec::<String>::new());
}

#[test]
fn an_observation_ended_by_an_error_keeps_its_files() {
    let setup = milling("files-error");
    set(&setup, "Out", "on_entry", json!({ "code": { "function": "orders.write_and_fail", "with": { "done": "Done" } } }));
    let id = setup.start(json!({ "model": "line.json", "length": "8h", "observations": 1 }));
    assert_eq!(setup.finished(&id)["state"], "failed");
    let results = setup.ok("run_results", json!({ "run": id }));
    let error = results["failed_observations"][0]["error"].as_str().unwrap();
    assert!(error.contains("`../outside.csv` isn't a file code may use"), "{error}");
    assert_eq!((&results["files_written"][0]["file"], &results["files_read"][0]["file"]), (&json!("until-then.csv"), &json!("orders.csv")));
    assert!(setup.folder.join(&format!(".crabsim/files/{id}/1/until-then.csv")).is_file());
}

/// How the scenario Day stands: current, the summary, and the files changed since.
fn day(setup: &Setup) -> (bool, String, Value) {
    let status = setup.ok("get_status", json!({ "path": "line.json" }));
    let day = &status["scenarios"][0];
    (day["current"].as_bool().unwrap(), day["summary"].as_str().unwrap().to_string(), day["changed_files"].clone())
}

fn check(setup: &Setup) -> String {
    let checked = setup.ok("run_scenarios", json!({ "path": "line.json" }));
    setup.catalogue.wait_for_runs();
    checked["runs"][0]["run"].as_str().unwrap().to_string()
}

#[test]
fn a_check_is_outdated_while_a_file_its_code_read_is_another() {
    let setup = milling("files-check");
    let first = check(&setup);
    let met = format!("met by {first}");
    assert_eq!(day(&setup), (true, met.clone(), Value::Null));
    // Saved again with the same content, it is as it was, also when asked again.
    touch(&setup, "orders.csv", 100);
    for _ in 0..2 {
        assert_eq!(day(&setup), (true, met.clone(), Value::Null));
    }

    let outdated = (false, format!("met by {first}, `orders.csv` has changed since"), json!(["orders.csv"]));
    // Of the same length, another one, none, and back.
    setup.folder.write("orders.csv", &THREE_FRAMES.replace('3', "2"));
    touch(&setup, "orders.csv", 200);
    assert_eq!(day(&setup), outdated);
    assert_eq!(setup.ok("run_results", json!({ "run": first }))["files_read"], json!([{ "file": "orders.csv", "changed_since": true }]));
    let status = setup.ok("get_status", json!({ "path": "line.json" }));
    assert_eq!((&status["next_step"]["kind"], &status["next_step"]["scenarios"]), (&json!("check"), &json!(["Day"])), "{status}");
    assert_eq!(setup.ok("query_results", json!({ "sql": "SELECT count(*) FROM runs" }))["rows"][0][0], 1, "a changed file starts no check");
    std::fs::remove_file(setup.folder.join("orders.csv")).unwrap();
    assert_eq!(day(&setup), outdated);
    setup.folder.write("orders.csv", THREE_FRAMES);
    assert!(day(&setup).0);

    // Checked again, it is of the file as it is; and one that wasn't there is outdated once it is.
    std::fs::remove_file(setup.folder.join("orders.csv")).unwrap();
    let second = check(&setup);
    assert_ne!(second, first);
    assert_eq!(day(&setup), (true, format!("not met by {second}"), Value::Null));
    assert_eq!(setup.ok("run_results", json!({ "run": second }))["files_read"], json!([{ "file": "orders.csv", "why_not": "it wasn't there", "changed_since": false }]));
    setup.folder.write("orders.csv", THREE_FRAMES);
    assert_eq!(day(&setup), (false, format!("not met by {second}, `orders.csv` has changed since"), json!(["orders.csv"])));
    let third = check(&setup);
    assert_eq!(day(&setup), (true, format!("met by {third}"), Value::Null));

    // One that can't be read, here for being a folder.
    std::fs::remove_file(setup.folder.join("orders.csv")).unwrap();
    std::fs::create_dir(setup.folder.join("orders.csv")).unwrap();
    assert!(!day(&setup).0);
    let fourth = check(&setup);
    assert_eq!(day(&setup), (true, format!("not met by {fourth}"), Value::Null));
    std::fs::remove_dir(setup.folder.join("orders.csv")).unwrap();
    assert!(!day(&setup).0);
}

#[test]
fn a_check_minds_the_remembered_file_only_where_code_reads_and_never_where_files_go() {
    let setup = milling("files-check-model");
    let first = check(&setup);
    set(&setup, "Done", "csv_writes", json!("never"));
    assert_eq!(day(&setup).1, format!("met by {first}"), "where a file goes changes no result");
    setup.folder.write("others.csv", "Product,Count,Start\nFrame,5,\n");
    set(&setup, "Orders", "csv_file", json!("others.csv"));
    let (current, summary, files) = day(&setup);
    assert!(!current && summary.contains("not checked since change") && files.is_null(), "code names no file: {summary}");
    setup.folder.write("orders.csv", "");
    assert!(day(&setup).1.ends_with(", `orders.csv` has changed since"), "{}", day(&setup).1);

    // Without code the file is only a note.
    setup.ok("edit_model", json!({ "path": "line.json", "changes": [{ "change": "restore_inheritance", "target": { "instance": "Out" }, "attribute": "on_entry" }] }));
    let mut file: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
    file.as_object_mut().unwrap().remove("hooks");
    let hash = setup.ok("read_model", json!({ "path": "line.json" }))["file_hash"].clone();
    setup.ok("write_model", json!({ "path": "line.json", "text": file.to_string(), "expected_hash": hash, "overwrite": true }));
    let plain = check(&setup);
    set(&setup, "Orders", "csv_file", json!("orders.csv"));
    assert_eq!(day(&setup), (true, format!("not met by {plain}"), Value::Null));
}

#[test]
fn a_stored_run_is_run_again_with_what_it_read() {
    let setup = milling("files-again");
    let id = run(&setup, json!({}));
    setup.folder.write("orders.csv", "Product,Count,Start\nDoor,9,\n");
    let decisions = |run: &str| setup.ok("get_decisions", json!({ "run": run, "object": "Mill" }));
    let of = |output: &Value| output["decisions"].as_array().unwrap().iter().filter(|made| made["by"] == "process_time").map(|made| made["class"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let again = decisions(&id);
    assert_eq!(of(&again), ["Frame", "Frame", "Frame"], "{again}");
    assert!(!again["notes"].to_string().contains("orders.csv"), "{again}");
    assert_eq!(of(&decisions(&run(&setup, json!({})))).len(), 9);
    // A run from before files were kept reads them as they are, and says so.
    let store = crabsim_catalogue::Store::open(&setup.folder.join(".crabsim")).unwrap();
    store.connection().execute("DELETE FROM files_read WHERE run = ?1", [&id]).unwrap();
    let unknown = decisions(&id);
    assert!(of(&unknown).len() == 9 && unknown["notes"].to_string().contains("Its code read `orders.csv` as the folder has it now"), "{unknown}");
}

#[test]
fn debugging_reads_files_and_writes_none() {
    let setup = milling("files-debug");
    let stopped = setup.ok("debug_start", json!({ "path": "line.json", "breakpoints": [{ "object": "Out", "call": 3 }] }));
    assert_eq!(stopped["call"]["function"], "orders.write", "{stopped}");
    setup.ok("debug_continue", json!({ "breakpoints": [] }));
    setup.ok("debug_stop", json!({}));
    assert!(!left(&setup) && !setup.folder.join(".crabsim/files").exists());
    // A stored run's, with what it read: the third MU is there whatever the file has become.
    let id = run(&setup, json!({}));
    std::fs::remove_file(setup.folder.join("orders.csv")).unwrap();
    let stopped = setup.ok("debug_start", json!({ "run": id, "breakpoints": [{ "object": "Out", "call": 3 }] }));
    assert_eq!(stopped["call"]["function"], "orders.write", "{stopped}");
}

#[test]
fn code_uses_only_csv_files_inside_the_models_folder() {
    let setup = milling("files-outside");
    let outside = common::TempFolder::new("files-elsewhere");
    outside.write("secret.csv", THREE_FRAMES);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside.path, setup.folder.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(outside.path.join("new.csv"), setup.folder.join("nothing.csv")).unwrap();
        std::os::unix::fs::symlink(setup.folder.join("line.json"), setup.folder.join("line.csv")).unwrap();
        std::os::unix::fs::symlink(setup.folder.join("orders.csv"), setup.folder.join("same.csv")).unwrap();
    }
    let read = |file: &str| {
        let mut model: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
        model["hooks"]["before_init"]["code"]["with"]["file"] = json!(file);
        setup.folder.write("asks.json", &model.to_string());
        let id = setup.start(json!({ "model": "asks.json", "length": "1h", "observations": 1 }));
        setup.finished(&id);
        setup.ok("run_results", json!({ "run": id }))
    };
    let absolute = outside.join("secret.csv").display().to_string();
    let mut refused = vec!["../x.csv", &absolute, "C:/x.csv", ".crabsim/x.csv", "exports/x.csv", "libraries/robots/v1/x.csv", "line.json", "orders"];
    if cfg!(unix) {
        refused.extend(["elsewhere/secret.csv", "elsewhere/new.csv", "nothing.csv", "line.csv"]);
    }
    for file in refused {
        let results = read(file);
        let error = results["failed_observations"][0]["error"].as_str().unwrap_or_else(|| panic!("{file} was read: {results}"));
        assert!(error.contains(&format!("`{file}` isn't a")), "{error}");
    }
    // Each file has one name, however code writes it.
    let mut names = vec!["./orders.csv"];
    if cfg!(unix) {
        names.push("same.csv");
    }
    for file in names {
        assert_eq!(read(file)["files_read"], json!([{ "file": "orders.csv", "changed_since": false }]), "{file}");
    }
}
