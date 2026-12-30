//! A project in one crabsim file (ADR 0049, spec issue 478 F4), through the operations, as people
//! and agents work on it: everything is in the file, a stop in the middle of a save leaves the old
//! step or the new one, a damaged or foreign file is refused rather than trusted, and someone else
//! who opens an open one only looks.

mod common;

use common::TempFolder;
use crabsim_catalogue::{make_file, safety_copies, window_on, Catalogue, ErrorKind, Looking, OperationError, Settings, Source};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Out","exit":1,"entrance":1}]}"#;

/// A crabsim file in a folder of its own, with a crabsim home for each of who works on it.
struct Project {
    folder: TempFolder,
}

struct Who(Catalogue);

impl Who {
    fn ok(&self, name: &str, input: Value) -> Value {
        self.0.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"))
    }

    fn err(&self, name: &str, input: Value) -> OperationError {
        self.0.call(name, input).expect_err("should be refused")
    }

    fn read(&self, path: &str) -> String {
        self.0.folder().tree().read_text(path).unwrap()
    }

    /// Runs the line for a day, 2 observations, giving the run's name.
    fn run(&self) -> String {
        let run = self.ok("start_run", json!({ "model": "line.json", "length": "1d", "observations": 2 }))["run"].as_str().unwrap().to_string();
        self.0.wait_for_runs();
        run
    }

    fn runs(&self) -> i64 {
        self.ok("query_results", json!({ "sql": "SELECT count(*) FROM runs" }))["rows"][0][0].as_i64().unwrap()
    }

    fn move_out(&self, x: f64) {
        self.ok("move_instances", moved(x));
    }
}

fn moved(x: f64) -> Value {
    json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": x, "y": 0 } }] })
}

impl Project {
    fn empty(name: &str) -> Project {
        let project = Project { folder: TempFolder::new(name) };
        make_file(&project.file()).unwrap();
        project
    }

    /// With `line.json`.
    fn new(name: &str) -> Project {
        let project = Project::empty(name);
        project.user().ok("write_model", json!({ "path": "line.json", "text": LINE }));
        project
    }

    fn file(&self) -> PathBuf {
        self.folder.join("Seat line.crabsim")
    }

    fn home(&self, whose: &str) -> PathBuf {
        self.folder.join(whose)
    }

    fn try_as(&self, source: Source, whose: &str) -> Result<Who, OperationError> {
        let mut settings = Settings::new(self.file(), source);
        settings.home = Some(self.home(whose));
        Catalogue::open(settings).map(Who)
    }

    fn user(&self) -> Who {
        self.try_as(Source::Cli, "home").unwrap()
    }

    fn agent(&self) -> Who {
        let agent = self.try_as(Source::Mcp, "home").unwrap();
        agent.0.set_client_name("claude-code");
        agent
    }

    /// What lies beside the file.
    fn beside(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.folder.path).unwrap().flatten().filter(|entry| entry.path().is_file()).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }
}

#[test]
fn a_file_holds_the_models_their_history_and_the_results() {
    let project = Project::new("all");
    let user = project.user();
    let first = user.read("line.json");
    user.move_out(7.0);
    let second = user.read("line.json");
    let run = user.run();
    user.ok("copy_model", json!({ "from": "line.json", "to": "night/line.json" }));
    assert_eq!(project.beside(), ["Seat line.crabsim", "Seat line.crabsim-shm", "Seat line.crabsim-wal", "~$Seat line.crabsim"]);
    drop(user);
    assert_eq!(project.beside(), ["Seat line.crabsim"], "nothing stays beside a closed file");

    // Sent to someone else, everything is there.
    let sent = Project { folder: TempFolder::new("sent") };
    std::fs::copy(project.file(), sent.file()).unwrap();
    let user = sent.user();
    assert_eq!(user.ok("list_models", json!({}))["models"].as_array().unwrap().len(), 2);
    assert_eq!(user.read("line.json"), second);
    assert_eq!(user.ok("run_results", json!({ "run": run }))["state"], "done");
    let into = user.ok("query_results", json!({ "sql": "SELECT count(*) FROM statistics WHERE statistic = 'mus_in'" }));
    assert!(into["rows"][0][0].as_i64().unwrap() >= 2, "{into}");
    user.ok("undo_model", json!({ "path": "line.json" }));
    assert_eq!(user.read("line.json"), first);
    user.ok("redo_model", json!({ "path": "line.json" }));
    assert_eq!(user.read("line.json"), second);
    assert_eq!(user.ok("get_status", json!({ "path": "line.json" })).get("changed_outside"), None);
    user.ok("delete_model", json!({ "path": "line.json" }));
    assert_eq!(user.ok("list_models", json!({}))["models"].as_array().unwrap().len(), 1);
}

#[test]
fn a_path_is_one_file_whatever_its_capitals() {
    let project = Project::new("capitals");
    let user = project.user();
    user.ok("move_instances", json!({ "path": "LINE.json", "moves": [{ "name": "Out", "position": { "x": 9, "y": 0 } }] }));
    assert_eq!(user.ok("list_models", json!({}))["models"].as_array().unwrap().len(), 1);
    assert_eq!(user.ok("get_history", json!({ "path": "line.json" }))["entries"].as_array().unwrap().len(), 1);
    assert_eq!(user.err("copy_model", json!({ "from": "line.json", "to": "Line.JSON" })).kind, ErrorKind::AlreadyExists);
}

#[test]
fn an_agent_works_in_a_file_as_in_a_folder() {
    let project = Project::new("agent");
    let (user, agent) = (project.user(), project.agent());
    assert_eq!(agent.err("move_instances", moved(8.0)).kind, ErrorKind::NotEditor);
    agent.ok("claim_model", json!({ "path": "line.json", "goal": "more room", "doing": "moving Out" }));
    agent.move_out(8.0);
    assert_eq!(user.err("move_instances", moved(9.0)).kind, ErrorKind::NotEditor);
    user.ok("take_model", json!({ "path": "line.json" }));
    user.move_out(9.0);
    let entries = user.ok("get_history", json!({ "path": "line.json" }));
    assert_eq!(entries["entries"][1]["author"], "agent-1 (claude-code)", "{entries}");
    assert_eq!(entries["entries"][1]["doing"], "moving Out");
    // Nothing is changed outside crabsim, so there is nothing to adopt, and adopting drops nothing.
    user.ok("adopt_model", json!({ "path": "line.json" }));
    assert_eq!(user.ok("get_history", json!({ "path": "line.json" }))["entries"].as_array().unwrap().len(), 2);
    // Its drafts lie on this computer, not in the file.
    let drafts = agent.0.drafts_folder().unwrap();
    assert!(drafts.starts_with(std::fs::canonicalize(project.home("home")).unwrap()) || drafts.starts_with(project.home("home")), "{}", drafts.display());
    assert!(drafts.is_dir());
}

#[test]
fn a_query_reads_the_results_but_not_the_projects_files() {
    let project = Project::new("query");
    let user = project.user();
    user.run();
    for table in ["files", "contents", "versions", "entries", "about"] {
        let refused = user.err("query_results", json!({ "sql": format!("SELECT * FROM {table}") }));
        assert!(refused.message.contains("prohibited"), "{table}: {refused}");
    }
    user.ok("query_results", json!({ "sql": "SELECT id, label FROM runs" }));
}

// ---------- Stopped in the middle ----------

/// Changes the line again and again until it is killed, as the test below has it do.
#[test]
#[ignore = "started by the test below, which kills it"]
fn a_program_that_is_killed() {
    let Some(folder) = std::env::var_os("CRABSIM_TEST_KILLED") else { return };
    let mut settings = Settings::new(Path::new(&folder).join("Seat line.crabsim"), Source::Cli);
    settings.home = Some(Path::new(&folder).join("home"));
    let user = Who(Catalogue::open(settings).unwrap());
    println!("open");
    for x in 0..u32::MAX {
        user.move_out(f64::from(x));
        if x % 7 == 6 {
            user.ok("undo_model", json!({ "path": "line.json", "steps": 3 }));
        }
        if x == 5 {
            user.ok("start_run", json!({ "model": "line.json", "length": "300d", "observations": 200 }));
        }
    }
}

#[test]
fn a_program_killed_while_it_saves_leaves_a_whole_step() {
    let project = Project::new("killed");
    let mut steps = 0;
    for round in 0..40u64 {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_program_that_is_killed", "--ignored", "--nocapture"])
            .env("CRABSIM_TEST_KILLED", &project.folder.path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut said = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
        assert!(said.any(|line| line.unwrap().ends_with("open")));
        std::thread::sleep(Duration::from_micros(3_000 + round * 7_919 % 90_000));
        child.kill().unwrap();
        child.wait().unwrap();

        let user = project.user();
        let text = user.read("line.json");
        let history = user.ok("get_history", json!({ "path": "line.json", "limit": 200 }));
        let entries = history["entries"].as_array().unwrap();
        steps += entries.len();
        // The model and its history are of one step, so it can be undone, and redone to the same.
        if entries.iter().any(|entry| entry["undone"] == false) {
            user.ok("undo_model", json!({ "path": "line.json" }));
            user.ok("redo_model", json!({ "path": "line.json" }));
            assert_eq!(user.read("line.json"), text, "round {round}");
        }
        let whole = user.0.folder().tree().stamp("line.json").unwrap();
        assert_eq!(whole.size, text.len() as u64);
        // What its runs were writing counts for nothing.
        let half = user.ok("query_results", json!({ "sql": "SELECT count(*) FROM statistics s WHERE NOT EXISTS (SELECT 1 FROM observations o WHERE o.run = s.run AND o.number = s.observation)" }));
        assert_eq!(half["rows"][0][0], 0, "round {round}");
    }
    assert!(steps > 0, "the programs were killed before they changed anything");
}

// ---------- Damaged and foreign files ----------

/// Opens the file and reads all there is in it, which may be refused, but never panics.
fn look_through(project: &Project, home: &str) -> Result<(), OperationError> {
    let user = project.try_as(Source::Cli, home)?;
    let call = |name: &str, input: Value| user.0.call(name, input).map(drop);
    call("list_models", json!({}))?;
    call("read_model", json!({ "path": "line.json" }))?;
    call("get_history", json!({ "path": "line.json" }))?;
    call("undo_model", json!({ "path": "line.json" }))?;
    call("query_results", json!({ "sql": "SELECT * FROM runs" }))?;
    call("run_results", json!({ "run": "run-1" }))?;
    call("move_instances", moved(20.0))
}

#[test]
fn a_damaged_file_is_refused_with_a_reason_and_never_a_panic() {
    let project = Project::new("damaged");
    let user = project.user();
    for x in 0..5 {
        user.move_out(f64::from(x));
    }
    user.run();
    drop(user);
    let whole = std::fs::read(project.file()).unwrap();
    look_through(&project, "home").unwrap();

    let mut refused = 0;
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for round in 0..150 {
        let mut bytes = whole.clone();
        match round % 3 {
            // Cut short.
            0 => bytes.truncate(random(whole.len())),
            // One byte or many changed.
            1 => {
                let at = random(whole.len());
                bytes[at] ^= 1 + random(255) as u8;
            }
            _ => {
                for _ in 0..200 {
                    let at = random(whole.len());
                    bytes[at] = random(256) as u8;
                }
            }
        }
        std::fs::write(project.file(), &bytes).unwrap();
        for end in ["-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(project.folder.join(&format!("Seat line.crabsim{end}")));
        }
        if let Err(error) = look_through(&project, "damaged") {
            refused += 1;
            assert!(error.message.len() > 20, "{error}");
        }
    }
    assert!(refused > 90, "only {refused} of 150 damaged files were refused");
}

#[test]
fn a_file_that_isnt_crabsims_is_refused() {
    let project = Project::new("foreign");
    drop(project.user());
    let whole = std::fs::read(project.file()).unwrap();
    let refused = |what: &str| {
        let error = project.try_as(Source::Cli, "home").map(drop).expect_err(what);
        assert!(error.message.contains(what), "{error}");
        error.kind
    };
    let with = |sql: &str| {
        std::fs::write(project.file(), &whole).unwrap();
        rusqlite::Connection::open(project.file()).unwrap().execute_batch(sql).unwrap();
    };
    for sql in [
        "CREATE TRIGGER t AFTER INSERT ON files BEGIN DELETE FROM contents; END",
        "CREATE VIEW v AS SELECT 1",
        "CREATE TABLE more (x)",
        "DROP TABLE versions",
        "DROP TABLE runs; CREATE VIEW runs AS SELECT 1",
        "ALTER TABLE files ADD COLUMN x TEXT DEFAULT 1",
        "PRAGMA user_version = 0",
    ] {
        with(sql);
        assert_eq!(refused("tables that aren't crabsim's"), ErrorKind::Damaged, "{sql}");
    }
    with("PRAGMA application_id = 7");
    assert_eq!(refused("it is no crabsim file"), ErrorKind::Damaged);
    std::fs::write(project.file(), "").unwrap();
    assert_eq!(refused("cut short, or no crabsim file"), ErrorKind::Damaged);
    std::fs::write(project.file(), LINE.repeat(4)).unwrap();
    // Its models were copied as it was opened, and the refusal says where.
    assert_eq!(refused("crabsim kept a copy"), ErrorKind::Damaged);

    with("PRAGMA user_version = 2; UPDATE about SET value = '9.1.0'");
    assert_eq!(refused("needs crabsim 9.1.0 or later"), ErrorKind::TooNew);
    with("PRAGMA user_version = 2; UPDATE about SET value = 'evil text'");
    assert_eq!(refused("needs a newer crabsim or later"), ErrorKind::TooNew);
}

#[test]
fn a_new_file_replaces_nothing() {
    let project = Project::new("new");
    assert_eq!(make_file(&project.file()).unwrap_err().kind, ErrorKind::AlreadyExists);
    assert_eq!(make_file(&project.folder.join("line.json")).unwrap_err().kind, ErrorKind::InvalidInput);
    assert_eq!(project.user().read("line.json").matches("Drain").count(), 1);
}

// ---------- Safety copies ----------

#[test]
fn opening_a_file_keeps_a_copy_of_its_models() {
    let project = Project::new("copies");
    let user = project.user();
    let text = user.read("line.json");
    user.run();
    drop(user);
    let copies = safety_copies(&project.file(), &project.home("home"));
    assert_eq!(copies.len(), 1, "one in ten minutes is enough");

    // A copy is a file of its own, with the models and no results.
    let kept = Project { folder: TempFolder::new("kept") };
    std::fs::copy(&copies[0].path, kept.file()).unwrap();
    let user = kept.user();
    assert_eq!(user.read("line.json"), text);
    assert_eq!(user.runs(), 0);
    assert_eq!(user.ok("get_history", json!({ "path": "line.json" }))["entries"], json!([]));
}

// ---------- Open elsewhere ----------

#[test]
fn someone_else_looks_at_an_open_file_and_changes_nothing() {
    let project = Project::new("looking");
    let owner = project.user();
    owner.run();
    let theirs = project.try_as(Source::Cli, "someone elses home").unwrap();
    assert!(matches!(theirs.0.looking(), Some(Looking::OpenElsewhere { .. })), "{:?}", theirs.0.looking());
    let refused = theirs.err("move_instances", moved(30.0));
    assert_eq!(refused.kind, ErrorKind::OnlyLooking);
    assert!(refused.message.contains("has it open on"), "{refused}");
    // Runs work, but aren't kept.
    assert_eq!(theirs.run(), "run-2");
    assert_eq!(theirs.ok("run_results", json!({ "run": "run-2" }))["state"], "done");
    owner.move_out(31.0);
    drop(theirs);
    assert_eq!(owner.runs(), 1);
    drop(owner);
    // Nobody has it any more.
    let theirs = project.try_as(Source::Cli, "someone elses home").unwrap();
    assert_eq!(theirs.0.looking(), None);
    theirs.move_out(32.0);
}

/// As long as a program reads what was there before a save, SQLite can't move the save from its log
/// into the file. The safety copy made at opening does so, and it is slow on a slow disk.
#[test]
fn someone_else_sees_what_was_saved_while_a_program_read() {
    let project = Project::new("read-meanwhile");
    let owner = project.user();
    let reader = rusqlite::Connection::open(project.file()).unwrap();
    reader.execute_batch("BEGIN; SELECT count(*) FROM files").unwrap();
    owner.run();
    owner.move_out(30.0);
    let theirs = project.try_as(Source::Cli, "someone elses home").unwrap();
    assert!(theirs.0.looking().is_some());
    assert_eq!(theirs.runs(), 1);
    assert_eq!(theirs.read("line.json"), owner.read("line.json"));
    assert_eq!(theirs.run(), "run-2");
}

#[test]
fn a_window_on_a_file_is_found_while_it_is_open() {
    let project = Project::new("window-on");
    let (file, home) = (project.file(), project.home("home"));
    assert_eq!(window_on(&file, &home), None);
    assert_eq!(window_on(&project.folder.join("none.crabsim"), &home), None);
    let window = project.try_as(Source::Ui, "home").unwrap();
    let work = window_on(&file, &home).expect("a window has it");
    assert_eq!(work, window.0.folder().crabsim_folder());
    let round_about = project.folder.path.join("home/../Seat line.crabsim");
    assert_eq!(window_on(&round_about, &home), Some(work), "the same file, named another way");
    assert_eq!(window_on(&file, &project.home("another home")), None, "somebody else's window");
    drop(window);
    let _cli = project.user();
    assert_eq!(window_on(&file, &home), None, "the command line is no window");
}

#[cfg(unix)]
#[test]
fn a_file_that_cant_be_written_is_looked_at() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new("read-only");
    std::fs::set_permissions(project.file(), std::fs::Permissions::from_mode(0o444)).unwrap();
    if std::fs::File::options().write(true).open(project.file()).is_ok() {
        return; // The superuser writes everywhere.
    }
    let user = project.user();
    assert_eq!(user.0.looking(), Some(&Looking::ReadOnly));
    assert_eq!(user.err("move_instances", moved(3.0)).kind, ErrorKind::OnlyLooking);
    user.run();
}

// ---------- Together ----------

#[test]
fn the_window_an_agent_and_the_cli_work_at_once_while_a_run_is_stored() {
    let project = Project::new("together");
    let window = project.try_as(Source::Ui, "home").unwrap();
    window.ok("copy_model", json!({ "from": "line.json", "to": "agents.json" }));
    // Many objects, so an observation's figures are many rows.
    let instances: Vec<Value> = (0..1_500)
        .flat_map(|n| [json!({ "name": format!("In {n}"), "class": "Source", "attributes": { "interval": "600" } }), json!({ "name": format!("Out {n}"), "class": "Drain" })])
        .collect();
    let connections: Vec<Value> = (0..1_500).map(|n| json!({ "from": format!("In {n}"), "to": format!("Out {n}"), "exit": 1, "entrance": 1 })).collect();
    window.ok("write_model", json!({ "path": "large.json", "text": json!({ "format_version": 3, "instances": instances, "connections": connections }).to_string() }));
    let cli = project.user();
    let run = cli.ok("start_run", json!({ "model": "large.json", "length": "1d", "observations": 12 }))["run"].clone();

    let agent = project.agent();
    agent.ok("claim_model", json!({ "path": "agents.json", "goal": "g", "doing": "d" }));
    let slowest = std::thread::scope(|scope| {
        let agents = scope.spawn(|| {
            for x in 0..40 {
                agent.ok("move_instances", json!({ "path": "agents.json", "moves": [{ "name": "Out", "position": { "x": x, "y": 1 } }] }));
            }
        });
        let reads = scope.spawn(|| {
            for _ in 0..20 {
                cli.ok("query_results", json!({ "sql": "SELECT object, avg(value) FROM statistics GROUP BY object" }));
            }
        });
        let mut slowest = Duration::ZERO;
        for x in 0..40 {
            let began = Instant::now();
            window.move_out(f64::from(x));
            slowest = slowest.max(began.elapsed());
        }
        agents.join().unwrap();
        reads.join().unwrap();
        slowest
    });
    // Not a measurement, which `performance-trade-offs.md` has, but no save may wait for a run or
    // a query to end.
    assert!(slowest < Duration::from_secs(3), "a save took {slowest:?}");
    cli.0.wait_for_runs();
    let results = window.ok("run_results", json!({ "run": run }));
    assert_eq!(results["state"], "done");
    let rows = window.ok("query_results", json!({ "sql": "SELECT count(DISTINCT observation), count(*) % 12 FROM statistics" }));
    assert_eq!(rows["rows"][0], json!([12, 0]));
    assert_eq!(window.ok("get_history", json!({ "path": "agents.json", "limit": 200 }))["entries"].as_array().unwrap().len(), 40);
}

// ---------- Libraries ----------

const BELTS: &str = r#"{"format_version":1,"name":"conveyors","version":1,"classes":[{"name":"Belt","parent":"Station","attributes":{"process_time":"00:00:04"}}]}"#;

/// `line.json` using a library installed on this computer.
fn with_belts(name: &str) -> Project {
    let project = Project::empty(name);
    project.folder.write("home/libraries/conveyors/v1/library.json", BELTS);
    let line = LINE.replacen("\"instances\":[", "\"libraries\":{\"conveyors\":1},\"instances\":[{\"name\":\"Work\",\"class\":\"conveyors/Belt\"},", 1);
    project.user().ok("write_model", json!({ "path": "line.json", "text": line }));
    project
}

fn what(user: &Who, path: &str) -> Vec<String> {
    user.ok("get_history", json!({ "path": path }))["entries"].as_array().unwrap().iter().map(|entry| entry["what"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_library_drafts_steps_undo_and_redo_in_a_file() {
    let project = with_belts("draft-steps");
    let user = project.user();
    const DRAFT: &str = "libraries/conveyors/drafts/line/library.json";
    let there = || user.0.folder().tree().has_file(DRAFT);
    let write = |text: &str| drop(user.ok("write_code", json!({ "path": "line.json", "library": "conveyors", "module": "conveyors", "file": "src/lib.rs", "text": text })));
    write("// one\n");
    write("// two\n");
    assert_eq!(what(&user, "line.json"), ["add the code module of library conveyors"], "a step of the model's, as its draft's library.json changed");
    let first = user.read(DRAFT);
    user.ok("discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }));
    assert!(!there());
    write("// three\n");
    assert_eq!(what(&user, "line.json")[..2], ["add the code module of library conveyors", "draft library conveyors again"]);
    // Back past the draft made again and the one thrown away, and forth.
    for _ in 0..2 {
        user.ok("undo_model", json!({ "path": "line.json" }));
    }
    assert!(!there());
    user.ok("undo_model", json!({ "path": "line.json" }));
    assert_eq!(user.read(DRAFT), first);
    assert_eq!(user.read("libraries/conveyors/drafts/line/conveyors/src/lib.rs"), "// two\n");
    user.ok("redo_model", json!({ "path": "line.json" }));
    assert!(!there());
}

#[test]
fn a_copy_of_a_model_takes_its_own_draft_alone_along() {
    let project = with_belts("draft-copies");
    let user = project.user();
    // The draft of `line/night.json` lies in the folder of `line.json`'s.
    user.ok("copy_model", json!({ "from": "line.json", "to": "line/night.json" }));
    for path in ["line.json", "line/night.json"] {
        user.ok("write_code", json!({ "path": path, "library": "conveyors", "module": "conveyors", "file": "src/lib.rs", "text": format!("// {path}\n") }));
    }
    user.ok("copy_model", json!({ "from": "line/night.json", "to": "spare/night.json" }));
    assert_eq!(user.ok("copy_model", json!({ "from": "line.json", "to": "spare.json" }))["drafts_copied"], json!(["conveyors"]));
    let of = |name: &str| user.read(&format!("libraries/conveyors/drafts/{name}/conveyors/src/lib.rs"));
    assert_eq!((of("spare"), of("spare/night")), ("// line.json\n".to_string(), "// line/night.json\n".to_string()));
    user.ok("delete_model", json!({ "path": "spare.json" }));
    assert_eq!(of("spare/night"), "// line/night.json\n");
}

#[test]
fn an_agent_proposes_a_library_that_lies_beside_the_file() {
    let project = with_belts("crablib");
    let user = project.user();
    let exported = project.folder.join("belts.crablib");
    user.ok("export_library", json!({ "library": "conveyors", "version": 1, "file": exported.display().to_string() }));
    let agent = project.agent();
    agent.ok("claim_model", json!({ "path": "line.json", "goal": "g", "doing": "d" }));
    let import = |file: &str| json!({ "path": "line.json", "reason": "r", "import_library": { "file": file } });
    let missing = agent.err("add_request", import("none.crablib"));
    assert!(missing.message.contains("isn't a .crablib"), "{missing}");
    agent.ok("add_request", import("belts.crablib"));
    user.ok("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
}

// ---------- The same as a folder ----------

/// What crabsim reads of a project comes from a `FileTree`: a crabsim file's answers as a folder's
/// does, whatever is asked, and a change to it is seen by the tree that is there already.
#[test]
fn a_files_tree_answers_as_a_folder_does() {
    let folder = TempFolder::new("tree-folder");
    let project = Project::empty("tree-file");
    let (in_folder, in_file) = (Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap(), project.user());
    let trees = [in_folder.folder().tree().clone(), in_file.0.folder().tree().clone()];
    let same = |when: &str| {
        for path in ["", "line.json", "plant", "plant/line.json", "plant/line.json/x", "plan", "plant/", "code", "nothing", "nothing/line.json", "Hallé/50% _.json", "Hallé"] {
            let of = trees.each_ref().map(|tree| {
                let inner = tree.folder(path);
                // crabsim's own folder isn't in a file.
                let folders: Vec<String> = inner.folders().into_iter().filter(|name| !name.starts_with('.')).collect();
                let read = tree.read(path).map_err(|error| error.kind() == std::io::ErrorKind::NotFound).ok();
                (tree.has_file(path), tree.has_folder(path), inner.files(), folders, inner.files_ending("json"), read, tree.stamp(path).map(|stamp| stamp.size))
            });
            assert_eq!(of[0], of[1], "`{path}` {when}");
        }
    };
    let both = |name: &str, input: Value| {
        in_folder.call(name, input.clone()).unwrap();
        in_file.ok(name, input);
    };
    same("with nothing there");
    for path in ["line.json", "plant/line.json", "plant/night/line.json", "Hallé/50% _.json"] {
        both("write_model", json!({ "path": path, "text": LINE }));
    }
    same("with models");
    both("move_instances", moved(4.0));
    both("delete_model", json!({ "path": "plant/night/line.json" }));
    std::fs::remove_dir(folder.join("plant/night")).unwrap();
    same("after a change and a deletion");
    both("undo_model", json!({ "path": "line.json" }));
    same("after an undo");
}

// ---------- Saving when the user says so ----------

/// Every row of every table, as far as the project goes: the numbers given out to runs and
/// changes since are never given again.
fn everything(project: &Project) -> Vec<String> {
    let connection = rusqlite::Connection::open(project.file()).unwrap();
    let list = |sql: &str| -> Vec<String> { connection.prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect() };
    let mut all = Vec::new();
    for table in list("SELECT name FROM sqlite_schema WHERE type = 'table' AND name != 'sqlite_sequence' ORDER BY name") {
        let mut statement = connection.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| (0..columns).map(|at| row.get::<_, rusqlite::types::Value>(at)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
        let mut rows: Vec<String> = rows.map(|row| format!("{table}: {:?}", row.unwrap())).collect();
        rows.sort();
        all.extend(rows);
    }
    all
}

/// A window on the project whose history keeps 5 changes, with saving left to the user.
fn by_hand(project: &Project) -> Who {
    let mut settings = Settings::new(project.file(), Source::Ui);
    settings.home = Some(project.home("home"));
    settings.history_changes = 5;
    let window = Who(Catalogue::open(settings).unwrap());
    window.ok("set_saving", json!({ "automatic": false }));
    window
}

/// How many changes and runs wait to be saved.
fn waiting(who: &Who) -> (u64, u64) {
    let unsaved = &who.ok("get_saving", json!({}))["unsaved"];
    (unsaved["changes"].as_u64().unwrap_or(0), unsaved["runs"].as_u64().unwrap_or(0))
}

#[test]
fn not_saving_goes_back_to_exactly_the_last_save() {
    let project = Project::new("discard");
    let window = by_hand(&project);
    window.ok("copy_model", json!({ "from": "line.json", "to": "second.json" }));
    // One that stays as it is.
    window.ok("copy_model", json!({ "from": "line.json", "to": "third.json" }));
    window.ok("move_instances", json!({ "path": "third.json", "moves": [{ "name": "Out", "position": { "x": 9, "y": 0 } }] }));
    for x in 0..4 {
        window.move_out(f64::from(x));
    }
    window.ok("undo_model", json!({ "path": "line.json" }));
    let (first, second, third) = (window.run(), window.run(), window.run());
    window.ok("label_run", json!({ "run": first, "label": "kept" }));
    assert_eq!(window.ok("save_project", json!({}))["saved"]["runs"], 3);
    assert_eq!(waiting(&window), (0, 0));
    let saved = everything(&project);

    // More changes than the history keeps, a new model, one deleted, and runs of before the save
    // forgotten and relabelled.
    for x in 0..12 {
        window.move_out(f64::from(20 + x));
    }
    window.ok("write_model", json!({ "path": "new.json", "text": LINE }));
    window.ok("delete_model", json!({ "path": "second.json" }));
    assert_eq!(waiting(&window), (14, 0));
    window.run();
    window.ok("label_run", json!({ "run": first, "label": "other" }));
    window.ok("forget_run", json!({ "run": first }));
    window.ok("label_run", json!({ "run": second, "label": "other" }));
    window.ok("forget_run", json!({ "run": third }));
    assert_eq!(waiting(&window), (17, 1));
    assert_eq!(window.runs(), 2);

    let discarded = window.ok("discard_unsaved", json!({}));
    assert_eq!((&discarded["discarded"]["changes"], &discarded["discarded"]["runs"]), (&json!(17), &json!(1)));
    assert_eq!(waiting(&window), (0, 0));
    assert_eq!(everything(&project), saved);
    assert_eq!(window.ok("discard_unsaved", json!({}))["discarded"], Value::Null);

    // The history goes on from there, back and forth, and no run gets a number a thrown away one had.
    window.ok("redo_model", json!({ "path": "line.json" }));
    window.ok("undo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(window.run(), "run-5");

    // A run forgotten goes for good with the save.
    window.ok("forget_run", json!({ "run": first }));
    window.ok("save_project", json!({}));
    assert_eq!(window.ok("query_results", json!({ "sql": "SELECT count(*) FROM statistics WHERE run = 'run-1'" }))["rows"][0][0], 0);
}

#[test]
fn a_change_undone_waits_for_nothing() {
    let project = Project::new("counting");
    let window = by_hand(&project);
    window.move_out(1.0);
    window.move_out(2.0);
    assert_eq!(waiting(&window), (2, 0));
    window.ok("undo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(waiting(&window), (0, 0));
    window.ok("redo_model", json!({ "path": "line.json", "steps": 2 }));
    assert_eq!(waiting(&window), (2, 0));
    window.ok("save_project", json!({}));
    // One the last save had, undone, and done again.
    window.ok("undo_model", json!({ "path": "line.json" }));
    assert_eq!(waiting(&window), (1, 0));
    window.ok("redo_model", json!({ "path": "line.json" }));
    assert_eq!(waiting(&window), (0, 0));
    // Several made by one command count once, as they are undone.
    window.0.begin_group();
    window.move_out(3.0);
    window.move_out(4.0);
    window.0.end_group();
    assert_eq!(waiting(&window), (1, 0));
    // A refused one counts nothing.
    window.err("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Nobody", "position": { "x": 0, "y": 0 } }] }));
    window.err("write_model", json!({ "path": "line.json/below.json", "text": LINE }));
    assert_eq!(waiting(&window), (1, 0));
    // Saving at once again saves them.
    assert_eq!(window.ok("set_saving", json!({ "automatic": true }))["saved"]["changes"], 1);
    window.move_out(5.0);
    window.run();
    assert_eq!(waiting(&window), (0, 0));
}

#[test]
fn only_the_user_saves_and_an_agent_is_told_it_waits() {
    let project = Project::new("waiting");
    let window = by_hand(&project);
    let agent = project.agent();
    agent.ok("claim_model", json!({ "path": "line.json", "goal": "g", "doing": "d" }));
    assert_eq!(agent.ok("get_status", json!({ "path": "line.json" })).get("unsaved"), None);
    agent.move_out(1.0);
    agent.ok("validate_model", json!({ "path": "line.json" }));
    agent.run();
    assert_eq!(waiting(&window), (1, 1), "the window sees what the agent's process marked");
    let told = agent.ok("get_status", json!({ "path": "line.json" }))["unsaved"].as_str().unwrap().to_string();
    assert!(told.starts_with("1 change and 1 run since ") && told.contains("wait for the user"), "{told}");
    for name in ["get_saving", "save_project", "discard_unsaved"] {
        agent.err(name, json!({}));
    }
    let cli = project.user();
    assert_eq!(cli.err("discard_unsaved", json!({})).kind, ErrorKind::FolderInUse);
    assert_eq!(cli.0.left_unsaved(), None, "the window asks");

    // The agent reads the model again before it changes it once more.
    window.ok("discard_unsaved", json!({}));
    assert_eq!(agent.runs(), 0);
    agent.err("move_instances", moved(2.0));
    agent.ok("read_model", json!({ "path": "line.json" }));
    agent.move_out(2.0);
    assert_eq!(waiting(&window), (1, 0));

    // Runs still going are stopped, but not another process's.
    let long = json!({ "model": "line.json", "length": "36500d", "observations": 50, "quick": true });
    let theirs = agent.ok("start_run", long.clone())["run"].clone();
    assert!(window.err("discard_unsaved", json!({})).message.contains(theirs.as_str().unwrap()));
    agent.ok("cancel_run", json!({ "run": theirs }));
    window.ok("start_run", long);
    window.ok("discard_unsaved", json!({}));
    assert_eq!((window.runs(), waiting(&window)), (0, (0, 0)));
}

#[test]
fn what_a_window_left_unsaved_waits_for_the_next_opening() {
    let project = Project::new("left");
    let window = by_hand(&project);
    // Without a window, an agent's changes are saved at once.
    drop(window);
    let agent = project.agent();
    agent.ok("claim_model", json!({ "path": "line.json", "goal": "g", "doing": "d" }));
    agent.move_out(1.0);
    let cli = project.user();
    assert_eq!((waiting(&cli), cli.0.left_unsaved()), ((0, 0), None));
    let saved = everything(&project);

    // A window gone without an answer, as in a crash, leaves its changes waiting, and what comes
    // after it waits with them.
    let window = by_hand(&project);
    window.ok("write_model", json!({ "path": "new.json", "text": LINE }));
    drop(window);
    agent.move_out(2.0);
    assert_eq!(cli.0.left_unsaved().unwrap().changes, 2);
    let window = project.try_as(Source::Ui, "home").unwrap();
    assert_eq!(window.0.left_unsaved().unwrap().count(), "2 changes");
    window.ok("discard_unsaved", json!({}));
    assert_eq!(everything(&project), saved);
}

#[test]
fn a_strangers_content_is_never_taken_for_another() {
    let project = Project::empty("forged");
    project.user().ok("write_model", json!({ "path": "line.json", "text": LINE.replace("Out", "Bad") }));
    let connection = rusqlite::Connection::open(project.file()).unwrap();
    let hash = {
        let other = Project::new("honest");
        rusqlite::Connection::open(other.file()).unwrap().query_row("SELECT hash FROM contents", [], |row| row.get::<_, String>(0)).unwrap()
    };
    connection.execute("UPDATE contents SET hash = ?1", [hash]).unwrap();
    drop(connection);
    let user = project.user();
    assert!(user.err("write_model", json!({ "path": "new.json", "text": LINE })).message.contains("damaged"));
    assert_eq!(user.ok("list_models", json!({}))["models"].as_array().unwrap().len(), 1);
}
