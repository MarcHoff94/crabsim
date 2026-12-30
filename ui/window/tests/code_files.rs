//! CSV files that a model's code reads and writes, in the window (ADR 0047, spec issue 447, F5): a
//! run on the canvas reads those beside the crabsim file and has its own written beside the drawing
//! thread, a stored run lists its files, and a check a file outdates says which. No window.

mod common;

use common::{FakeClock, Watched};
use crabsim_catalogue::{for_tests, Catalogue, Settings, Source};
use crabsim_window::code_writes::CodeWrites;
use crabsim_window::project_file::Unseen;
use crabsim_window::runs::{Runs, Shown};
use crabsim_window::stored::{FileRead, FileWritten};
use crabsim_window::view::ViewState;
use crabsim_window::workspace::Workspace;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const THREE_FRAMES: &str = "Product,Count,Start\nFrame,3,\n";

/// In -> Mill -> Out: before Init the orders of In are read from orders.csv, and each MU that leaves
/// is noted in left.csv.
fn milling(name: &str) -> (Folder, Workspace) {
    let folder = Folder(std::env::temp_dir().join(format!("crabsim-ui-code-files-{name}-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    std::fs::create_dir_all(&folder.0).unwrap();
    let module = crabsim_code::testing::build(&crabsim_code::testing::repository().join("catalogue/tests/modules/orders"), "orders");
    for_tests::put_in(&folder.0, "code/orders.wasm", std::fs::read(module).unwrap());
    std::fs::write(folder.0.join("orders.csv"), THREE_FRAMES).unwrap();
    let model = json!({
        "format_version": 5,
        "classes": [{ "name": "Frame", "parent": "MU" }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "60", "orders": "Orders" } },
            { "name": "Mill", "class": "Station", "position": { "x": 5, "y": 0 }, "attributes": { "process_time": "20" } },
            { "name": "Out", "class": "Drain", "position": { "x": 10, "y": 0 }, "attributes": { "on_entry": { "code": { "function": "orders.write", "with": { "done": "Done", "file": "left.csv" } } } } },
            { "name": "Orders", "class": "Order list", "position": { "x": 0, "y": 5 }, "attributes": { "rows": [["Frame", 1, null]], "csv_file": "orders.csv" } },
            { "name": "Done", "class": "Table", "position": { "x": 10, "y": 5 }, "attributes": { "columns": [{ "name": "Number", "type": "Int" }, { "name": "Chance", "type": "Float" }] } }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }],
        "hooks": { "before_init": { "code": { "function": "orders.read", "with": { "orders": "Orders", "file": "" } } } },
        "scenarios": [{ "name": "Day", "length": "1h", "observations": 1, "runs_by_itself": false }],
        "expectations": [{ "id": "e1", "text": "Out.mus_in since start >= 3", "scenarios": ["Day"] }]
    });
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    assert!(workspace.flaws().is_none());
    (folder, workspace)
}

fn watched(workspace: &Workspace) -> Watched {
    let clock = FakeClock::default();
    Watched { session: workspace.session(clock.clone()), clock, view: ViewState::new(workspace.description()) }
}

#[test]
fn a_run_on_the_canvas_reads_and_writes_the_files_beside_the_crabsim_file() {
    let (folder, workspace) = milling("live");
    let left = || std::fs::read_to_string(folder.0.join("left.csv")).ok().map(|text| text.lines().count() - 1);
    let mut writes = CodeWrites::default();
    let mut watched = watched(&workspace);
    watched.session.start().unwrap();
    let mut by_now = |watched: &mut Watched, secs: u64| {
        watched.at(secs);
        writes.give(workspace.catalogue().unwrap().project(), watched.view.take_written(), None);
        writes.finish();
        assert_eq!(writes.take_in(), []);
        (left(), writes.files().iter().map(|written| written.file.to_string()).collect::<Vec<_>>())
    };
    // Computed ahead of shown time, a file is written only once shown time gets there.
    assert_eq!(by_now(&mut watched, 70), (None, vec![]));
    assert_eq!(by_now(&mut watched, 85), (Some(1), vec!["left.csv".to_string()]));
    assert_eq!(by_now(&mut watched, 3000).0, Some(3), "the three orders of the file, not the model's one");
    // After a Reset the file is read again.
    std::fs::write(folder.0.join("orders.csv"), "Product,Count,Start\nFrame,5,\n").unwrap();
    watched.session.reset().unwrap();
    watched.frame();
    watched.session.start().unwrap();
    assert_eq!(by_now(&mut watched, 6000).0, Some(5));
}

/// The same in a crabsim file from someone else, which kept orders.csv (spec issue 478, F7 and F8).
#[test]
fn a_run_on_the_canvas_reads_what_a_crabsim_file_kept_until_its_code_is_allowed() {
    let (folder, workspace) = milling("kept");
    let (home, file) = (folder.0.join("their home"), folder.0.join("theirs/Line.crabsim"));
    drop(workspace);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let open = |home: &std::path::Path| {
        let mut settings = Settings::new(&file, Source::Ui);
        settings.home = Some(home.to_path_buf());
        let mut workspace = Workspace::try_open(settings).unwrap();
        assert!(workspace.open_model("line.json"));
        workspace
    };
    let beside = |name: &str| file.with_file_name(name);
    let mut writes = CodeWrites::default();
    let mut play = |workspace: &Workspace| {
        let mut watched = watched(workspace);
        watched.session.start().unwrap();
        watched.at(600);
        writes.give(workspace.catalogue().unwrap().project(), watched.view.take_written(), None);
        writes.finish();
        (workspace.kept_read(), beside("left.csv").is_file())
    };
    // Whoever made it has orders.csv beside it, which a run has the crabsim file keep.
    std::fs::copy(folder.0.join("Line.crabsim"), &file).unwrap();
    std::fs::copy(folder.0.join("orders.csv"), beside("orders.csv")).unwrap();
    let allow = |workspace: &Workspace| {
        let unseen = Unseen::read(workspace.catalogue().unwrap()).unwrap();
        assert_eq!(unseen.words(), "code that uses CSV files");
        assert!(Unseen::allow(workspace.catalogue().unwrap(), &[], Some(&unseen.code.unwrap().hash)).unwrap().is_empty());
    };
    let own = open(&home);
    allow(&own);
    assert_eq!(play(&own), (vec![], true));
    drop(own);
    std::fs::remove_file(beside("left.csv")).unwrap();

    // Someone else, whose code the user hasn't allowed: it reads what was kept and writes nothing.
    let theirs = open(&folder.0.join("another home"));
    assert_eq!(play(&theirs), (vec!["orders.csv".to_string()], false));
    allow(&theirs);
    assert_eq!(play(&theirs), (vec![], true));
    // Allowed, but not there any more.
    std::fs::remove_file(beside("orders.csv")).unwrap();
    assert_eq!(play(&theirs).0, ["orders.csv"]);
}

#[test]
fn a_stored_run_lists_its_files_and_a_check_says_which_changed() {
    let (folder, workspace) = milling("stored");
    let catalogue = workspace.catalogue().unwrap();
    let checked = catalogue.call("run_scenarios", json!({ "path": "line.json" })).unwrap();
    let experiment = catalogue.call("start_run", json!({ "model": "line.json", "length": "1h", "observations": 3 })).unwrap();
    catalogue.wait_for_runs();
    let (check, experiment) = (checked["runs"][0]["run"].as_str().unwrap().to_string(), experiment["run"].as_str().unwrap().to_string());

    let read = |changed_since| vec![FileRead { file: "orders.csv".into(), why_not: None, changed_since, kept: false }];
    let run = workspace.run_results(&experiment, 3).unwrap();
    assert_eq!(run.files.read, read(false));
    assert_eq!(run.files.written, [FileWritten { file: "left.csv".into(), observations: 3, itself: false, failed: vec![] }]);
    assert_eq!(run.files.written[0].words(), "one for each of 3 observations");
    assert!(PathBuf::from(run.files.folder.as_ref().unwrap()).join("2/left.csv").is_file());

    let day = || workspace.status().unwrap().scenarios[0].clone();
    assert!(day().current && day().changed_files.is_empty());
    std::fs::write(folder.0.join("orders.csv"), "Product,Count,Start\nFrame,2,\n").unwrap();
    let outdated = day();
    assert!(!outdated.current);
    assert_eq!(outdated.what_changed(), "orders.csv has changed since");
    assert!(outdated.summary.ends_with("orders.csv has changed since") && !outdated.summary.contains('`'), "{}", outdated.summary);
    assert!(outdated.summary.contains(&check));
    assert_eq!(outdated.verdict_text().0, "met, orders.csv has changed since");
    assert_eq!(workspace.status().unwrap().next_words(), "Run \"Day\": orders.csv has changed since.");

    // A run that read files is read again while it shows, unlike others that ended.
    let mut tab = Runs::default();
    tab.show(Shown::Run(experiment.clone()));
    let question = tab.ask(&experiment).unwrap();
    tab.read_run(question, Ok(run));
    assert!(tab.wants_reading() && !tab.unread());
    assert_eq!(workspace.run_results(&experiment, 3).unwrap().files.read, read(true));
}

/// What a frame has to do for a file of 100,000 rows that code writes, and what is done beside it.
#[test]
fn a_long_file_is_written_beside_the_drawing_thread() {
    let (folder, workspace) = milling("long");
    let text: String = (0..100_000).map(|row| format!("{row},Frame,0:00:50,a note\r\n")).collect();
    let mut writes = CodeWrites::default();
    let mut most = Duration::ZERO;
    let begun = std::time::Instant::now();
    for number in 0..20 {
        let from = std::time::Instant::now();
        let written = crabsim::WrittenFile { number, time: crabsim::SimTime::from_secs(number), table: 0, file: "long.csv".into(), text: text.as_str().into(), writes: crabsim::CsvWrites::PerRun };
        let made = from.elapsed();
        writes.give(workspace.catalogue().unwrap().project(), vec![written], None);
        assert_eq!(writes.take_in(), []);
        most = most.max(from.elapsed() - made);
    }
    writes.finish();
    println!("a frame giving a file of {} MB to be written {:.2} ms, 20 of them written {:.0} ms", text.len() / 1_000_000, most.as_secs_f64() * 1e3, begun.elapsed().as_secs_f64() * 1e3);
    assert_eq!(std::fs::metadata(folder.0.join("long.csv")).unwrap().len(), text.len() as u64);
    assert!(cfg!(debug_assertions) || most < Duration::from_millis(5), "the drawing thread waits: {most:?}");
}
