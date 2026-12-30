//! The headless CLI, run as its binary: a model file with a seed and a simulated length, then
//! each object's final statistics and how long the run took, and with a models folder, experiments
//! kept in the results store.

use crabsim::time::parse_time;
use crabsim::{demo, SimTime};
use std::process::{Command, Output};

/// The binary as a person's shell runs it: without the variables that make it an agent's
/// (ADR 0033), which the shell running these tests may set.
fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_crabsim"));
    command.env_remove("CRABSIM_AGENT").env_remove("CLAUDECODE");
    command
}

fn crabsim(args: &[&str]) -> Output {
    binary().args(args).output().expect("the binary runs")
}

/// The binary in an agent's shell, with `vars` set.
fn in_agents_shell(vars: &[(&str, &str)], args: &[&str]) -> Output {
    binary().envs(vars.iter().copied()).args(args).output().expect("the binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8 output")
}

/// The statistics the CLI prints, without the line naming the seed, and the line saying how long
/// the run took, which changes every time.
fn results(output: &Output) -> String {
    let printed = stdout(output);
    let results: Vec<&str> = printed.lines().filter(|line| !line.starts_with("crabsim:") && !line.starts_with("Ran ")).collect();
    assert!(results.len() > 10, "{printed}");
    results.join("\n")
}

#[test]
fn it_runs_a_model_file_headless_and_prints_each_objects_statistics() {
    let output = crabsim(&["--model", &demo_file(), "--seed", "3", "--length", "2:00:00"]);

    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    let model = demo::model();
    for id in 0..model.object_count() {
        let name = model.name(id).expect("every demo object has a name");
        assert!(printed.lines().any(|line| line.contains(name)), "no row for {name}:\n{printed}");
    }
    let mut run = model.build(3);
    run.init().unwrap();
    run.advance_to(parse_time("2:00:00").unwrap()).unwrap();
    let drain = run.state().objects.last().unwrap().statistics;
    assert!(drain.mus_in > 0);
    assert!(printed.contains(&format!("Drain: {} MUs", drain.mus_in)), "{printed}");
    assert!(printed.contains("seed 3"), "{printed}");
    assert!(printed.lines().any(|line| line.starts_with("Ran ") && line.contains("events")), "{printed}");
}

#[test]
fn the_same_seed_prints_the_same_results_and_another_seed_others() {
    let first = crabsim(&["--model", &demo_file(), "--seed", "5", "--length", "4:00:00"]);
    let again = crabsim(&["--model", &demo_file(), "--seed", "5", "--length", "4:00:00"]);
    let other = crabsim(&["--model", &demo_file(), "--seed", "6", "--length", "4:00:00"]);

    assert_eq!(results(&first), results(&again));
    assert_ne!(results(&first), results(&other));
}

#[test]
fn the_length_is_written_as_the_ui_shows_time() {
    let output = crabsim(&["--model", &demo_file(), "--length", "1d 00:00:30"]);

    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("1d 00:00:30"), "{printed}");
    assert_eq!(parse_time("1d 00:00:30"), Some(SimTime::from_secs(86_430)));
}

#[test]
fn the_length_is_typed_in_any_form_and_printed_as_the_ui_shows_time() {
    let output = crabsim(&["--model", &demo_file(), "--length", "5400s"]);

    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("for 01:30:00"), "{printed}");
}

#[test]
fn a_length_that_isnt_a_time_is_refused() {
    let output = crabsim(&["--model", &demo_file(), "--length", "soon"]);

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("soon"), "{error}");
}

fn demo_file() -> String {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../models/demo.json").to_string()
}

#[test]
fn a_single_run_needs_a_model_file() {
    let output = crabsim(&["--seed", "4", "--length", "4:00:00"]);
    assert!(!output.status.success(), "there is no built-in model to run any more");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--model"), "{}", String::from_utf8_lossy(&output.stderr));

    let from_file = crabsim(&["--model", &demo_file(), "--seed", "4", "--length", "4:00:00"]);
    assert!(from_file.status.success(), "{from_file:?}");
    assert!(stdout(&from_file).starts_with("crabsim: "), "the header names the file");
    assert!(stdout(&from_file).contains("demo.json"));
}

#[test]
fn an_invalid_model_file_prints_every_problem_and_runs_nothing() {
    let path = std::env::temp_dir().join(format!("crabsim-cli-invalid-{}.json", std::process::id()));
    let text = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"soon"}},
  {"name":"Out","class":"Drain","attributes":{"process_time":"10"}}],"connections":[
  {"from":"In","to":"Nowhere","exit":1,"entrance":1}]}"#;
    std::fs::write(&path, text).unwrap();
    let output = crabsim(&["--model", path.to_str().unwrap()]);
    std::fs::remove_file(&path).unwrap();

    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("/instances/0/attributes/interval \"In\": \"soon\" is not a time"), "{errors}");
    assert!(errors.contains("/connections/0/to \"In → Nowhere\": no instance is called `Nowhere`"), "{errors}");
    assert!(errors.contains("/instances/1/attributes/process_time \"Out\": a Drain has no attribute `process_time`"), "{errors}");
    assert!(!stdout(&output).contains("Ran "), "nothing ran");
}

#[test]
fn a_model_file_that_cant_be_read_is_refused() {
    let output = crabsim(&["--model", "no/such/model.json"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("can't be read"));
}

/// A models folder of its own holding the demo model, removed afterwards.
struct Models(std::path::PathBuf);

impl Models {
    fn new(name: &str) -> Models {
        let path = std::env::temp_dir().join(format!("crabsim-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::copy(demo_file(), path.join("demo.json")).unwrap();
        Models(path)
    }

    fn arg(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Models {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn run_runs_an_experiment_prints_its_results_and_keeps_them() {
    let models = Models::new("run");
    let output = crabsim(&["run", "--models", models.arg(), "--model", "demo.json", "--seed", "4", "--length", "2:00:00", "--observations", "3", "--label", "baseline"]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.starts_with("run-1 \"baseline\": demo.json, seed 4, 3 observations of 02:00:00"), "{printed}");
    assert!(printed.contains("Drain (Drain, Drain): all"), "a model this small is shown whole: {printed}");
    let lead_time = printed.lines().find(|line| line.starts_with("mean_lead_time_s")).expect("lead time is shown");
    assert!(lead_time.contains("00:0"), "as a time, as the UI shows it: {lead_time}");
    assert!(printed.contains("throughput_per_hour"), "{printed}");
    assert!(printed.contains("3 observations ended, none failed:"), "{printed}");
    assert!(!printed.contains("Observation"), "no table of observations by default: {printed}");
    assert!(models.0.join(".crabsim/results.sqlite").is_file());

    let detailed = stdout(&crabsim(&["results", "--models", models.arg(), "run-1", "--values"]));
    let table: Vec<&str> = detailed.lines().skip_while(|line| !line.starts_with("Observation")).take(4).collect();
    assert_eq!(table.len(), 4, "a header and 3 observations: {detailed}");

    // Each observation's reported seed reproduces it as a single run, also from the CLI.
    let query = crabsim(&["query", "--models", models.arg(), "SELECT o.seed, s.value FROM observations o JOIN statistics s ON s.run = o.run AND s.observation = o.number WHERE s.object = 'Drain' AND s.statistic = 'mus_in' ORDER BY o.number"]);
    assert!(query.status.success(), "{query:?}");
    let rows: Vec<Vec<String>> = stdout(&query).lines().skip(1).filter(|line| !line.ends_with("rows")).map(|line| line.split_whitespace().map(String::from).collect()).collect();
    assert_eq!(rows.len(), 3, "{}", stdout(&query));
    for row in rows {
        let single = crabsim(&["--model", &demo_file(), "--seed", &row[0], "--length", "2:00:00"]);
        let mus: f64 = row[1].parse().unwrap();
        assert!(stdout(&single).contains(&format!("Drain: {mus} MUs")), "seed {}: {}", row[0], stdout(&single));
    }
}

/// A crabsim file made by `crabsim new` and worked on with `--file` (ADR 0049).
#[test]
fn commands_work_on_a_crabsim_file() {
    let models = Models::new("file");
    let file = models.0.join("Seat line.crabsim").display().to_string();
    let on = |args: &[&str]| {
        let (command, rest) = args.split_first().unwrap();
        binary().env("CRABSIM_HOME", models.0.join("home")).arg(command).args(["--file", &file]).args(rest).output().unwrap()
    };
    let none = on(&["runs"]);
    assert!(!none.status.success() && stderr(&none).contains("`crabsim new` makes one"), "{none:?}");
    assert!(crabsim(&["new", &file]).status.success());
    assert!(!crabsim(&["new", &file]).status.success(), "it replaces nothing");

    let demo = std::fs::read_to_string(demo_file()).unwrap();
    let written = on(&["call", "write_model", &serde_json::json!({ "path": "demo.json", "text": demo }).to_string()]);
    assert!(written.status.success(), "{written:?}");
    let run = on(&["run", "--model", "demo.json", "--length", "2:00:00", "--observations", "2"]);
    assert!(run.status.success() && stdout(&run).contains("2 observations ended, none failed:"), "{run:?}");
    assert!(stdout(&on(&["runs"])).contains("run-1"));
    let edited = on(&["edit", "demo.json", "rename Drain to Shipping"]);
    assert!(edited.status.success(), "{edited:?}");
    assert!(stdout(&on(&["history", "demo.json"])).contains("Shipping"));
    assert!(on(&["undo", "demo.json", "--yes"]).status.success());

    // Without a window nothing waits, whatever the setting.
    assert!(stdout(&on(&["saving"])).contains("saved automatically"));
    assert!(stdout(&on(&["saving", "off"])).contains("when you say so"));
    assert!(on(&["edit", "demo.json", "rename Drain to Shipping"]).status.success());
    assert!(!on(&["saving"]).stdout.is_empty() && !stdout(&on(&["saving"])).contains("never saved"));
    assert!(stdout(&on(&["save"])).contains("Nothing waited"));
    assert!(stdout(&on(&["discard"])).contains("Nothing is unsaved"));
    assert!(stdout(&on(&["saving", "on"])).contains("saved automatically"));

    for (args, why) in [
        (vec!["runs"], "--models <MODELS>|--file <FILE>"),
        (vec!["runs", "--models", models.arg(), "--file", &file], "cannot be used with"),
        (vec!["runs", "--file", models.arg()], "is a folder"),
        (vec!["runs", "--file", &demo_file()], "it is no crabsim file"),
    ] {
        let refused = crabsim(&args);
        assert!(!refused.status.success() && stderr(&refused).contains(why), "{refused:?}");
    }
}

/// Puts a text into the closed crabsim file, as it comes in one made elsewhere.
fn put(file: &std::path::Path, path: &str, text: &str) {
    use sha2::Digest;
    use std::io::Write;
    let connection = rusqlite::Connection::open(file).unwrap();
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(text.as_bytes()).unwrap();
    let hash: String = sha2::Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    connection.execute("INSERT INTO contents (hash, size, packed) VALUES (?1, ?2, ?3)", (&hash, text.len() as i64, packed.finish().unwrap())).unwrap();
    connection.execute("INSERT INTO files (path, content, changed) SELECT ?1, id, 1 FROM contents WHERE hash = ?2", (path, &hash)).unwrap();
}

/// What a crabsim file from someone else brings is shown whole, and allowed only when asked to.
#[test]
fn unseen_shows_what_waits_in_a_crabsim_file_and_allows_it() {
    let models = Models::new("unseen");
    let file = models.0.join("Seat line.crabsim");
    assert!(crabsim(&["new", file.to_str().unwrap()]).status.success());
    let on = |args: &[&str]| binary().env("CRABSIM_HOME", models.0.join("home")).args(args).arg("--file").arg(&file).output().unwrap();
    assert_eq!(stdout(&on(&["unseen"])), "Nothing in it waits for your yes.\n");
    put(&file, "agent/skills/tidy/SKILL.md", "---\nname: tidy\ndescription: Tidies.\n---\nTidy \u{1b}[8mup.\n");
    put(&file, "code/orders.wasm", "it calls read_csv");

    let shown = on(&["unseen"]);
    let printed = stdout(&shown);
    assert!(shown.status.success(), "{shown:?}");
    for said in ["A skill for agents: tidy", "  | Tidy [8mup.\n", "code/orders.wasm", "--allow texts,code"] {
        assert!(printed.contains(said), "{said}: {printed}");
    }
    let skills = on(&["skills", "list"]);
    assert!(!stdout(&skills).contains("Tidies.") && stderr(&skills).contains("crabsim unseen"), "{skills:?}");

    let allowed = stdout(&on(&["unseen", "--allow", "texts"]));
    assert!(allowed.contains("agents started from now on") && !allowed.contains("runs from now on"), "{allowed}");
    assert!(stdout(&on(&["skills", "list"])).contains("Tidies."));
    let left = stdout(&on(&["unseen", "--allow", "code"]));
    assert!(!left.contains("A skill for agents") && left.contains("runs from now on"), "{left}");
    assert_eq!(stdout(&on(&["unseen"])), "Nothing in it waits for your yes.\n");
}

#[test]
fn a_crabsim_file_is_made_of_a_folder_shared_and_made_smaller() {
    let models = Models::new("share");
    let folder = models.0.join("outside");
    std::fs::create_dir_all(&folder).unwrap();
    // Paths are from the folder the shell is in, not from where the crabsim file lies.
    let at = |args: &[&str]| binary().env("CRABSIM_HOME", models.0.join("home")).current_dir(&folder).args(args).output().unwrap();
    let ok = |args: &[&str]| {
        let output = at(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        stdout(&output)
    };
    let demo = std::fs::read(models.0.join("demo.json")).unwrap();
    std::fs::create_dir_all(folder.join("models")).unwrap();
    std::fs::write(folder.join("models/demo.json"), &demo).unwrap();
    std::fs::write(folder.join("models/other.json"), &demo).unwrap();
    std::fs::create_dir_all(folder.join("files")).unwrap();
    let file = ["--file", "files/line.crabsim"];
    let on = |args: &[&str]| ok(&[&args[..1], &file, &args[1..]].concat());

    let missing = at(&["new", file[1], "--from", "models", "--model", "none.json"]);
    assert!(!missing.status.success() && stderr(&missing).contains("none.json"), "{missing:?}");
    let made = ok(&["new", file[1], "--from", "models", "--model", "demo.json"]);
    assert!(made.starts_with("Made files/line.crabsim with 1 model and 0 runs"), "{made}");
    for _ in 0..2 {
        on(&["run", "--model", "demo.json", "--length", "1:00:00", "--observations", "1"]);
    }

    let shared = on(&["share", "for Anna.crabsim", "--run", "run-2"]);
    assert!(shared.starts_with("Wrote for Anna.crabsim, ") && shared.contains("with the results of run-2 and without the undo history"), "{shared}");
    assert!(on(&["share", "bare.crabsim", "--no-results"]).contains("without results"));
    on(&["copy", "copy.crabsim"]);
    let runs = |file: &str| ok(&["runs", "--file", file]);
    assert!(runs("for Anna.crabsim").contains("run-2") && !runs("for Anna.crabsim").contains("run-1"));
    assert!(runs("copy.crabsim").contains("run-1"));
    let again = at(&["copy", "--file", file[1], "copy.crabsim"]);
    assert!(!again.status.success() && stderr(&again).contains("already exists"), "{again:?}");

    let sizes = on(&["size"]);
    assert!(sizes.contains("Undo history") && sizes.lines().any(|line| line.starts_with("run-1") && line.ends_with("old")), "{sizes}");
    let smaller = on(&["make-smaller", "--old-runs", "--history"]);
    assert!(smaller.starts_with("Deleted 2 runs and the undo history. The file was "), "{smaller}");

    assert!(on(&["readable-folder"]).contains("no readable folder"));
    assert!(on(&["readable-folder", "texts"]).contains("1 file so far"));
    assert_eq!(std::fs::read(folder.join("texts/demo.json")).unwrap(), demo, "byte for byte");
    on(&["edit", "demo.json", "rename Drain to Shipping"]);
    assert!(std::fs::read_to_string(folder.join("texts/demo.json")).unwrap().contains("Shipping"), "written before the command ends");
    on(&["readable-folder", "--off"]);
    assert!(folder.join("texts/demo.json").exists());
}

#[test]
fn runs_lists_the_runs_newest_first_and_results_prints_one() {
    let models = Models::new("runs");
    for label in ["first", "second"] {
        let output = crabsim(&["run", "--models", models.arg(), "--model", "demo.json", "--length", "1:00:00", "--label", label]);
        assert!(output.status.success(), "{output:?}");
    }
    let listed = stdout(&crabsim(&["runs", "--models", models.arg()]));
    let lines: Vec<&str> = listed.lines().collect();
    assert!(lines[0].starts_with("Run"), "{listed}");
    assert!(lines[1].starts_with("run-2  second"), "{listed}");
    assert!(lines[2].starts_with("run-1  first"), "{listed}");
    assert!(lines[1].contains("cli") && lines[1].contains("done"), "{listed}");

    let results = crabsim(&["results", "--models", models.arg(), "run-1", "--object", "Station 1"]);
    assert!(results.status.success(), "{results:?}");
    let printed = stdout(&results);
    assert!(printed.starts_with("run-1 \"first\": demo.json, seed 0, 10 observations"), "the defaults: {printed}");
    assert!(printed.contains("Station 1 (Demo station, Station): chosen"), "{printed}");
    assert!(!printed.contains("Drain (Drain"), "only what was asked for: {printed}");

    let missing = crabsim(&["results", "--models", models.arg(), "run-9"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("run-9"));
}

#[test]
fn query_refuses_to_change_the_store() {
    let models = Models::new("query");
    let output = crabsim(&["query", "--models", models.arg(), "DELETE FROM runs"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("SELECT"));
    let output = crabsim(&["query", "--models", models.arg(), "SELECT 1 AS one"]);
    assert_eq!(stdout(&output), "one\n  1\n1 row\n");
}

#[test]
fn a_folder_holding_source_code_is_refused_as_a_models_folder() {
    let repository = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let output = crabsim(&["runs", "--models", repository]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("source code"));
    assert!(!std::path::Path::new(repository).join(".crabsim").exists(), "nothing was written");
}

#[test]
fn an_invalid_model_is_refused_by_run_with_every_problem() {
    let models = Models::new("invalid");
    std::fs::write(models.0.join("broken.json"), r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"soon"}}],"connections":[
  {"from":"In","to":"Nowhere","exit":1,"entrance":1}]}"#).unwrap();
    let output = crabsim(&["run", "--models", models.arg(), "--model", "broken.json"]);
    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("/instances/0/attributes/interval \"In\": \"soon\" is not a time"), "{errors}");
    assert!(errors.contains("/connections/0/to \"In → Nowhere\": no instance is called `Nowhere`"), "{errors}");
}

#[test]
fn a_run_whose_process_was_killed_is_interrupted() {
    let models = Models::new("killed");
    // Killed when dropped, so a failing assertion never leaves a run of a hundred years going.
    struct Killed(std::process::Child);
    impl Drop for Killed {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Killed(
        binary()
        .args(["run", "--models", models.arg(), "--model", "demo.json", "--length", "36500d", "--observations", "2"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let catalogue = || crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Cli)).unwrap();
    let status = || catalogue().call("run_status", serde_json::json!({ "run": "run-1" }));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !status().is_ok_and(|status| status["state"] == "running") {
        assert!(std::time::Instant::now() < deadline, "the run never started");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(status().unwrap()["state"], "running", "its process is alive");

    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let status = status().unwrap();
    assert_eq!(status["state"], "interrupted", "{status}");
    let runs = stdout(&crabsim(&["runs", "--models", models.arg()]));
    assert!(runs.lines().nth(1).unwrap().contains("interrupted"), "{runs}");
}

// ---------- Changing models, as the user ----------

fn crabsim_with_stdin(args: &[&str], input: &str) -> Output {
    use std::io::Write;
    let mut child = binary()
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the binary runs");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// An agent on the folder: a catalogue opened as the MCP server is, alive while it's kept.
fn agent(models: &Models) -> crabsim_catalogue::Catalogue {
    let agent = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Mcp)).unwrap();
    agent.set_client_name("test-agent");
    agent
}

/// Station 1 slower, as a line of commands for `crabsim edit`.
const SLOWER: &str = "set Station 1.process_time 0:11";

/// The same as set_instance_values' input, but for its `path`.
const SLOWER_VALUES: &str = r#""values": [{ "name": "Station 1", "attribute": "process_time", "value": "0:11" }]"#;

#[test]
fn edit_needs_a_file_adopted_then_applies_commands_given_or_from_stdin() {
    let models = Models::new("edit");
    let refused = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-"], SLOWER);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("adopt"), "the copied demo was never saved by crabsim: {}", stderr(&refused));

    let adopted = crabsim(&["adopt", "--models", models.arg(), "demo.json"]);
    assert!(adopted.status.success(), "{adopted:?}");
    assert!(stdout(&adopted).contains("demo.json adopted"), "{}", stdout(&adopted));

    let edited = crabsim(&["edit", "--models", models.arg(), "demo.json", SLOWER]);
    assert!(edited.status.success(), "{edited:?}");
    assert!(stdout(&edited).contains("1 command applied"), "{}", stdout(&edited));
    assert!(std::fs::read_to_string(models.0.join("demo.json")).unwrap().contains("00:00:11"));

    let from_stdin = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-"], "move Drain to 40 0\nmove Drain by 1 0\n");
    assert!(from_stdin.status.success(), "{from_stdin:?}");
    assert!(stdout(&from_stdin).contains("2 commands applied"), "{}", stdout(&from_stdin));

    // A line leaving a problem is saved, and says how many it has.
    let broken = crabsim(&["edit", "--models", models.arg(), "demo.json", "set Station 1.capacity 0"]);
    assert!(broken.status.success(), "{broken:?}");
    assert!(stdout(&broken).contains("It has 1 problem: crabsim validate lists them"), "{}", stdout(&broken));
    ok(&["edit", "--models", models.arg(), "demo.json", "set Station 1.capacity 1"]);
    // One of the wrong type isn't (ADR 0044): it is refused, saying how such a value is written.
    let refused = crabsim(&["edit", "--models", models.arg(), "demo.json", "set Station 1.process_time soon"]);
    assert!(!refused.status.success() && stderr(&refused).contains("\"soon\" is not a Time: write it as text"), "{refused:?}");

    let stale = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-", "--expected-hash", "0000"], SLOWER);
    assert!(!stale.status.success());
    assert!(stderr(&stale).contains("0000"), "{}", stderr(&stale));

    let bad = crabsim(&["edit", "--models", models.arg(), "demo.json", "remove Nobody"]);
    assert!(!bad.status.success());
    assert!(stderr(&bad).contains("Nobody"), "{}", stderr(&bad));
}

/// Windows PowerShell 5.1 puts a byte order mark before what it pipes to a program, and its
/// `Set-Content -Encoding utf8` before what it writes to a file.
#[test]
fn edit_and_call_read_json_that_begins_with_a_byte_order_mark() {
    let models = Models::new("byte-order-mark");
    ok(&["adopt", "--models", models.arg(), "demo.json"]);
    let from_stdin = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-"], &format!("\u{feff}{SLOWER}\r\nmove Drain to 40 0\r\n"));
    assert!(from_stdin.status.success(), "{}", stderr(&from_stdin));
    assert!(stdout(&from_stdin).contains("2 commands applied"), "{}", stdout(&from_stdin));

    let called = crabsim_with_stdin(&["call", "--models", models.arg(), "get_status", "-"], "\u{feff}{\"path\": \"demo.json\"}\r\n");
    assert!(called.status.success(), "{}", stdout(&called));
    assert!(stdout(&called).contains("\"scenarios\""), "{}", stdout(&called));
}

#[test]
fn attributes_prints_each_value_and_where_it_comes_from() {
    let models = Models::new("attributes");
    let printed = stdout(&crabsim(&["attributes", "--models", models.arg(), "demo.json", "Station 1"]));
    assert!(printed.contains("Station 1 (Demo station, Station)"), "{printed}");
    let line = |name: &str| printed.lines().find(|line| line.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {printed}")).to_string();
    assert!(line("process_time").contains("instance"), "{printed}");
    assert!(line("failures").contains("class Demo station"), "{printed}");
    assert!(line("starting_mus").contains("built in"), "{printed}");
    assert!(line("description").contains("class Demo station"), "{printed}");
    let source = stdout(&crabsim(&["attributes", "--models", models.arg(), "demo.json", "Source", "--class"]));
    assert!(source.lines().any(|line| line.starts_with("interval") && line.contains("00:00:00") && line.contains("built in")), "a built-in Source's interval is 0: {source}");
    assert!(printed.contains("changed outside crabsim"), "the copied demo isn't adopted: {printed}");

    let class = stdout(&crabsim(&["attributes", "--models", models.arg(), "demo.json", "Demo station", "--class"]));
    assert!(class.lines().any(|line| line.starts_with("failures") && line.contains("class Demo station")), "{class}");
    let missing = crabsim(&["attributes", "--models", models.arg(), "demo.json", "Nobody"]);
    assert!(!missing.status.success());
}

#[test]
fn the_user_sees_and_manages_the_agents_claims() {
    let models = Models::new("editors");
    assert!(crabsim(&["adopt", "--models", models.arg(), "demo.json"]).status.success());
    let first = agent(&models);
    let second = agent(&models);
    first.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "a faster line", "doing": "making Station 4 faster" })).unwrap();
    let in_use = second.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "x", "doing": "checking the drain" })).unwrap_err().to_json();
    assert_eq!(in_use["kind"], "model_in_use");
    let id = |agent: &crabsim_catalogue::Catalogue| agent.call("get_editors", serde_json::json!({})).unwrap()["you"].as_str().unwrap().to_string();
    let (first_id, second_id) = (id(&first), id(&second));
    let editor = || first.call("get_editors", serde_json::json!({ "path": "demo.json" })).unwrap()["files"][0]["editor"].clone();

    let shown = stdout(&crabsim(&["editors", "show", "--models", models.arg(), "demo.json"]));
    for part in [first_id.as_str(), "test-agent", "a faster line", "making Station 4 faster"] {
        assert!(shown.contains(part), "{part} in {shown}");
    }

    let refused = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-"], SLOWER);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("--take-over"), "{}", stderr(&refused));
    let lent = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-", "--take-over"], SLOWER);
    assert!(lent.status.success(), "{lent:?}");
    assert_eq!(editor(), first_id.as_str(), "a take-over is for one command: the agent keeps its claim");
    let change = serde_json::json!({ "path": "demo.json", "description": "agent" });
    assert_eq!(first.call("set_model_description", change.clone()).unwrap_err().to_json()["kind"], "model_changed", "the agent reads the model again first");
    first.call("set_model_description", change).unwrap();

    assert!(crabsim(&["editors", "revoke", "--models", models.arg(), "demo.json"]).status.success());
    assert_eq!(first.call("get_editors", serde_json::json!({ "path": "demo.json" })).unwrap()["files"], serde_json::json!([]));
    assert!(!crabsim(&["editors", "revoke", "--models", models.arg(), "demo.json"]).status.success(), "nobody holds it now");
    second.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "a checked drain", "doing": "checking the drain" })).unwrap();

    assert!(crabsim(&["editors", "block", "--models", models.arg(), &second_id]).status.success());
    let blocked = second.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "x", "doing": "y" })).unwrap_err().to_json();
    assert_eq!(blocked["kind"], "blocked");
    let everything = stdout(&crabsim(&["editors", "show", "--models", models.arg()]));
    assert!(everything.contains("Blocked") && everything.contains(&second_id), "every file, and the blocked agents: {everything}");
    assert!(crabsim(&["editors", "unblock", "--models", models.arg(), &second_id]).status.success());
    assert!(!crabsim(&["queue", "show", "--models", models.arg()]).status.success(), "`queue` went with the edit queue");
}

#[test]
fn compare_prints_each_figures_difference_and_whether_it_is_clear() {
    let models = Models::new("compare");
    for (label, seed) in [("one", "1"), ("two", "2"), ("again", "1")] {
        let output = crabsim(&["run", "--models", models.arg(), "--model", "demo.json", "--length", "2:00:00", "--observations", "3", "--seed", seed, "--label", label]);
        assert!(output.status.success(), "{output:?}");
    }
    let output = crabsim(&["compare", "--models", models.arg(), "run-1", "run-2", "--object", "Drain"]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.starts_with("run-2 \"two\" minus run-1 \"one\": not paired, because the runs used different seeds"), "{printed}");
    let mus_in = printed.lines().find(|line| line.trim_start().starts_with("mus_in")).unwrap_or_else(|| panic!("{printed}"));
    assert!(mus_in.contains("welch") && (mus_in.contains("yes") || mus_in.contains("no")), "{mus_in}");

    let same = stdout(&crabsim(&["compare", "--models", models.arg(), "run-1", "run-3", "--object", "Drain"]));
    assert!(same.contains(": paired") && same.contains("Unchanged in every observation: Drain"), "the same seed twice: {same}");
    let missing = crabsim(&["compare", "--models", models.arg(), "run-1", "run-9"]);
    assert!(!missing.status.success());
}

// ---------- describe, graph and export ----------

/// Runs the CLI on a models folder, which must succeed, giving what it printed.
fn ok(args: &[&str]) -> String {
    let output = crabsim(args);
    assert!(output.status.success(), "{args:?} failed: {}", stderr(&output));
    stdout(&output)
}

#[test]
fn describe_prints_a_models_summary_from_a_file_or_a_run() {
    let models = Models::new("describe");
    let printed = ok(&["describe", "--models", models.arg(), "--model", "demo.json"]);
    assert!(printed.contains("14 instances"), "{printed}");
    assert!(printed.contains("The demo model: a Source"), "the model's description: {printed}");
    assert!(printed.lines().any(|line| line.contains("Demo station") && line.contains("12")), "instances per class: {printed}");
    assert!(printed.contains("Sources (1): Source"), "{printed}");
    assert!(printed.contains("Drains (1): Drain"), "{printed}");
    assert!(printed.contains("Station 4 (3 successors)"), "the widest branch point: {printed}");
    assert!(printed.contains("Source reaches Drain past 4 to 6 objects"), "{printed}");
    assert!(printed.contains("No loops"), "{printed}");
    assert!(printed.contains("No problems"), "{printed}");

    ok(&["run", "--models", models.arg(), "--model", "demo.json", "--length", "1:00", "--observations", "1"]);
    let from_run = ok(&["describe", "--models", models.arg(), "--run", "run-1"]);
    assert!(from_run.contains("14 instances"), "{from_run}");

    let neither = crabsim(&["describe", "--models", models.arg()]);
    assert!(!neither.status.success());
    assert!(stderr(&neither).contains("either"), "{}", stderr(&neither));
}

#[test]
fn describe_prints_the_problems_of_a_model_with_problems() {
    let models = Models::new("describe-broken");
    std::fs::write(models.0.join("broken.json"), r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"soon"}}],"connections":[
  {"from":"In","to":"Nowhere","exit":1,"entrance":1}]}"#).unwrap();
    let printed = ok(&["describe", "--models", models.arg(), "--model", "broken.json"]);
    assert!(printed.contains("2 problems"), "{printed}");
    assert!(printed.contains("Nowhere"), "{printed}");
}

#[test]
fn graph_answers_each_kind_of_question() {
    let models = Models::new("graph");
    let graph = |args: &[&str]| {
        let mut all = vec!["graph"];
        all.extend_from_slice(&args[..1]);
        all.extend(["--models", models.arg(), "--model", "demo.json"]);
        all.extend_from_slice(&args[1..]);
        ok(&all)
    };

    let neighbours = graph(&["neighbours", "Station 4"]);
    assert!(neighbours.contains("Predecessors") && neighbours.contains("Station 3"), "{neighbours}");
    let successors = neighbours.split("Successors").nth(1).expect("successors listed");
    assert!(["Station 4a", "Station 4b", "Station 4c"].iter().all(|name| successors.contains(name)), "{neighbours}");

    let upstream = graph(&["upstream", "Drain", "--steps", "1"]);
    assert!(upstream.lines().any(|line| line.trim_start().starts_with('1') && line.contains("Station 7")), "{upstream}");
    assert!(upstream.contains("4 instances"), "{upstream}");
    let downstream = graph(&["downstream", "Station 5"]);
    assert!(downstream.contains("Station 5c") && downstream.contains("Drain") && !downstream.contains("Station 4"), "{downstream}");

    let paths = graph(&["paths", "Source", "Drain"]);
    assert!(paths.contains("Shortest: Source -> Station 1 -> Station 2 -> Station 5 -> Station 5a -> Drain"), "{paths}");
    assert!(paths.contains("6 paths"), "{paths}");
    let critical = graph(&["paths", "Source", "Drain", "--weight", "process_time", "--largest"]);
    assert!(critical.contains("By process_time, in seconds, largest total first:"), "{critical}");
    let first = critical.lines().nth(1).unwrap();
    assert!(first.contains("118") && first.contains("Station 4c -> Station 7 -> Drain"), "the critical path first: {critical}");
    assert!(critical.contains("Weighing 0, without the value: Source, Drain"), "{critical}");

    let around = graph(&["subgraph-around", "Station 2", "--steps", "1"]);
    assert!(around.contains("Station 1 -> Station 2") && around.contains("Station 2 -> Station 5"), "{around}");

    let found = graph(&["find-instances", "--class", "Demo station", "--where", "process_time > 0:20"]);
    assert!(found.contains("Station 4") && found.contains("Station 7") && found.contains("2 instances"), "{found}");
    assert!(found.contains("process_time = 00:00:25"), "the values it matched: {found}");
    let at_least = graph(&["find-instances", "--where", "process_time >= 0:25"]);
    assert!(at_least.contains("Station 4") && at_least.contains("2 instances"), "{at_least}");

    let tree = graph(&["class-tree", "--instances"]);
    let station = tree.lines().position(|line| line.trim_start().starts_with("Station ")).expect("Station listed");
    let demo = tree.lines().position(|line| line.trim_start().starts_with("Demo station")).expect("Demo station listed");
    assert!(demo > station && tree.lines().nth(demo).unwrap().starts_with("  "), "Demo station indented below Station: {tree}");
    assert!(tree.contains("Station 4c"), "instance names with --instances: {tree}");

    let unknown = crabsim(&["graph", "neighbours", "--models", models.arg(), "--model", "demo.json", "Nobody"]);
    assert!(!unknown.status.success() && stderr(&unknown).contains("Nobody"));
    let bad_condition = crabsim(&["graph", "find-instances", "--models", models.arg(), "--model", "demo.json", "--where", "process_time soon"]);
    assert!(!bad_condition.status.success());
}

#[test]
fn export_writes_a_model_into_exports_and_says_where() {
    let models = Models::new("export");
    let printed = ok(&["export", "--models", models.arg(), "--model", "demo.json", "--format", "graphml"]);
    assert!(printed.contains("exports/demo.graphml"), "{printed}");
    assert!(models.0.join("exports").join("demo.graphml").is_file());
    let csv = ok(&["export", "--models", models.arg(), "--model", "demo.json", "--format", "neo4j-csv"]);
    assert_eq!(csv.lines().filter(|line| line.contains("exports/demo/")).count(), 5, "{csv}");
    let refused = crabsim(&["export", "--models", models.arg(), "--model", "demo.json", "--format", "dot"]);
    assert!(!refused.status.success());
}

#[test]
fn while_a_window_has_the_folder_the_cli_reads_and_runs_but_changes_nothing() {
    let models = Models::new("ui-holds");
    ok(&["adopt", "--models", models.arg(), "demo.json"]);
    let window = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Ui)).unwrap();

    let edit = crabsim(&["edit", "--models", models.arg(), "demo.json", "move Drain to 30 0"]);
    assert!(!edit.status.success());
    assert!(stderr(&edit).contains("window"), "{}", stderr(&edit));
    let revoke = crabsim(&["editors", "revoke", "--models", models.arg(), "demo.json"]);
    assert!(!revoke.status.success() && stderr(&revoke).contains("window"), "{}", stderr(&revoke));
    let undo = crabsim(&["undo", "--models", models.arg(), "demo.json"]);
    assert!(!undo.status.success() && stderr(&undo).contains("window"), "{}", stderr(&undo));
    ok(&["history", "--models", models.arg(), "demo.json"]);
    ok(&["editors", "show", "--models", models.arg()]);
    ok(&["attributes", "--models", models.arg(), "demo.json", "Station 1"]);
    ok(&["describe", "--models", models.arg(), "--model", "demo.json"]);

    drop(window);
    ok(&["edit", "--models", models.arg(), "demo.json", "move Drain to 30 0"]);
}

#[test]
fn validate_lists_problems_and_warnings_and_graph_distribution_gives_a_ranking() {
    let models = Models::new("distribution");
    // Split sends to Quick (5 s) or Slow (40 s), both into Out, and Lost into nothing.
    std::fs::write(
        models.0.join("weighted.json"),
        r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Split","class":"Station","attributes":{"distribution":{"weighted":{"by":"process_time"}}}},
  {"name":"Quick","class":"Station","attributes":{"process_time":"5"}},
  {"name":"Slow","class":"Station","attributes":{"process_time":"40"}},
  {"name":"Lost","class":"Station"},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Split","exit":1,"entrance":1},
  {"from":"Split","to":"Slow","exit":1,"entrance":1},
  {"from":"Split","to":"Quick","exit":2,"entrance":1},
  {"from":"Quick","to":"Out","exit":1,"entrance":1},
  {"from":"Slow","to":"Out","exit":1,"entrance":2}]}"#,
    )
    .unwrap();
    let validated = ok(&["validate", "--models", models.arg(), "weighted.json"]);
    assert!(validated.contains("No problems"), "{validated}");
    assert!(validated.contains("2 warnings:") && validated.contains("/instances/4 \"Lost\": no Source reaches it"), "{validated}");

    let ranked = ok(&["graph", "distribution", "--models", models.arg(), "--model", "weighted.json", "Split"]);
    assert!(ranked.contains("Split ranks its successors by its best route onward to a Drain, process_time smallest first:"), "{ranked}");
    let quick = ranked.lines().position(|line| line.contains("Quick")).expect("Quick listed");
    let slow = ranked.lines().position(|line| line.contains("Slow")).expect("Slow listed");
    assert!(quick < slow, "Quick's route is the lighter: {ranked}");
    let round_robin = ok(&["graph", "distribution", "--models", models.arg(), "--model", "weighted.json", "In"]);
    assert_eq!(round_robin, "In takes its successors round robin, in turn: Split\n");

    std::fs::write(models.0.join("broken.json"), r#"{"format_version":2,"instances":[{"name":"x","class":"Nothing"}]}"#).unwrap();
    let broken = crabsim(&["validate", "--models", models.arg(), "broken.json"]);
    assert!(!broken.status.success(), "a model with problems fails");
    assert!(stdout(&broken).contains("1 problem:"), "{}", stdout(&broken));
}

// ---------- history, undo and redo ----------

#[test]
fn history_lists_the_changes_and_undo_and_redo_step_through_them() {
    let models = Models::new("undo");
    let file = models.0.join("demo.json");
    ok(&["adopt", "--models", models.arg(), "demo.json"]);
    assert!(ok(&["history", "--models", models.arg(), "demo.json"]).contains("no change history yet"));
    let before = std::fs::read_to_string(&file).unwrap();
    let edited = crabsim_with_stdin(&["edit", "--models", models.arg(), "demo.json", "-"], SLOWER);
    assert!(edited.status.success(), "{edited:?}");

    let history = ok(&["history", "--models", models.arg(), "demo.json"]);
    assert!(history.contains("set Station 1.process_time 0:11"), "{history}");
    assert!(history.contains("the user"), "{history}");

    let undone = ok(&["undo", "--models", models.arg(), "demo.json"]);
    assert!(undone.contains("Undone: set Station 1.process_time 0:11"), "{undone}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert!(ok(&["history", "--models", models.arg(), "demo.json"]).contains("undone"));

    let redone = ok(&["redo", "--models", models.arg(), "demo.json"]);
    assert!(redone.contains("Redone: set Station 1.process_time 0:11"), "{redone}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("00:00:11"));

    let nothing = crabsim(&["redo", "--models", models.arg(), "demo.json"]);
    assert!(!nothing.status.success());
    assert!(stderr(&nothing).contains("nothing to redo"), "{}", stderr(&nothing));
}

#[test]
fn undo_names_an_agents_change_before_undoing_it_and_needs_a_take_over_past_its_claim() {
    let models = Models::new("undo-agent");
    let file = models.0.join("demo.json");
    ok(&["adopt", "--models", models.arg(), "demo.json"]);
    let before = std::fs::read_to_string(&file).unwrap();
    let agent = agent(&models);
    agent.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "a slower line", "doing": "slowing Station 1" })).unwrap();
    agent.call("set_instance_values", serde_json::from_str(&format!(r#"{{"path": "demo.json", {SLOWER_VALUES}}}"#)).unwrap()).unwrap();

    let asked = crabsim(&["undo", "--models", models.arg(), "demo.json"]);
    assert!(!asked.status.success());
    assert!(stderr(&asked).contains("set Station 1.process_time 0:11") && stderr(&asked).contains("agent-1 (test-agent)") && stderr(&asked).contains("--yes"), "{}", stderr(&asked));
    assert_ne!(std::fs::read_to_string(&file).unwrap(), before, "nothing was undone");

    let held = crabsim(&["undo", "--models", models.arg(), "demo.json", "--yes"]);
    assert!(!held.status.success());
    assert!(stderr(&held).contains("--take-over"), "{}", stderr(&held));

    ok(&["undo", "--models", models.arg(), "demo.json", "--yes", "--take-over"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

/// A folder holding the example model with code and its module in `code/`.
fn folder_with_code(name: &str) -> std::path::PathBuf {
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-code-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("code")).unwrap();
    let repository = crabsim_code::testing::repository();
    std::fs::copy(repository.join("code-examples/routing/every-nth.json"), folder.join("every-nth.json")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), folder.join("code/routing.wasm")).unwrap();
    folder
}

#[test]
fn a_model_with_code_runs_with_its_module_and_logs_to_the_file_asked_for() {
    let folder = folder_with_code("logs");
    let log = folder.join("code.log");
    let output = crabsim(&["--model", folder.join("every-nth.json").to_str().unwrap(), "--length", "2:00:00", "--code-log", log.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.lines().any(|line| line.starts_with("code: routing, SHA-256 ") && line.len() == "code: routing, SHA-256 ".len() + 64), "{printed}");
    let lines: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], "00:00:00  -  routing.report: Drain has taken 0 MUs");
    assert!(lines[2].starts_with("02:00:00  -  routing.report: Drain has taken "), "{lines:?}");
    // Every third MU goes left.
    let row = |name: &str| printed.lines().find(|line| line.split_whitespace().nth(1) == Some(name)).unwrap().split_whitespace().nth(3).unwrap().parse::<u64>().unwrap();
    assert!((row("Right") as i64 - 2 * row("Left") as i64).abs() <= 2, "{printed}");
    // How the code performed, apart from the engine: the report after Init and every hour.
    assert!(printed.lines().any(|line| line.starts_with("Code, ") && line.ends_with("% of the wall time")), "{printed}");
    let report = printed.lines().find(|line| line.starts_with("routing.report ")).expect("the report's row");
    assert_eq!(report.split_whitespace().nth(2), Some("3"), "{report}");
    assert!(printed.lines().any(|line| line.starts_with("routing.every_nth  Fork")), "{printed}");
}

#[test]
fn a_run_by_itself_writes_the_files_its_code_names_and_an_experiment_ones_of_its_own() {
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-code-files");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("code")).unwrap();
    let module = crabsim_code::testing::build(&crabsim_code::testing::repository().join("catalogue/tests/modules/orders"), "orders");
    std::fs::copy(module, folder.join("code/orders.wasm")).unwrap();
    let model = serde_json::json!({
        "format_version": 5,
        "classes": [{ "name": "Frame", "parent": "MU" }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60", "orders": "Orders" } },
            { "name": "Out", "class": "Drain", "attributes": { "on_entry": { "code": { "function": "orders.write", "with": { "done": "Done", "file": "left.csv" } } } } },
            { "name": "Orders", "class": "Order list", "attributes": { "csv_file": "orders.csv" } },
            { "name": "Done", "class": "Table", "attributes": { "columns": [{ "name": "Number", "type": "Int" }, { "name": "Chance", "type": "Float" }] } }
        ],
        "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }],
        "hooks": { "before_init": { "code": { "function": "orders.read", "with": { "orders": "Orders", "file": "" } } } }
    });
    std::fs::write(folder.join("line.json"), model.to_string()).unwrap();
    std::fs::write(folder.join("orders.csv"), "Product,Count,Start\nFrame,3,\n").unwrap();

    let models = folder.to_str().unwrap();
    let printed = ok(&["run", "--models", models, "--model", "line.json", "--length", "1h", "--observations", "2"]);
    assert!(printed.contains("Its code read orders.csv\n2 observations wrote left.csv, each its own in "), "{printed}");
    assert!(!folder.join("left.csv").exists());

    let printed = ok(&["--model", folder.join("line.json").to_str().unwrap(), "--length", "1h"]);
    assert!(printed.contains("\nIts code wrote left.csv\n"), "{printed}");
    assert_eq!(std::fs::read_to_string(folder.join("left.csv")).unwrap().lines().count(), 4, "a heading and a row for each MU");

    // One it can't write, here for being a folder, it names, and the run stands.
    std::fs::remove_file(folder.join("left.csv")).unwrap();
    std::fs::create_dir(folder.join("left.csv")).unwrap();
    let output = crabsim(&["--model", folder.join("line.json").to_str().unwrap(), "--length", "1h"]);
    assert!(output.status.success() && stderr(&output).contains("left.csv") && !stdout(&output).contains("Its code wrote"), "{output:?}");
}

#[test]
fn a_model_whose_module_is_missing_says_so_and_runs_nothing() {
    let folder = folder_with_code("missing");
    std::fs::remove_file(folder.join("code/routing.wasm")).unwrap();
    let output = crabsim(&["--model", folder.join("every-nth.json").to_str().unwrap()]);
    assert!(!output.status.success());
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("/instances/1/attributes/distribution/code/function \"Fork\": there is no code module `routing`: no file code/routing.wasm"), "{errors}");
}

/// The one scenario the tests' expectations count in: four hours without breakdowns.
fn short() -> serde_json::Value {
    serde_json::json!([{ "name": "Short", "length": "4:00:00", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] }])
}

/// The demo model with expectations, in a models folder.
fn demo_with_expectations(models: &Models) -> std::path::PathBuf {
    let mut model: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(demo_file()).unwrap()).unwrap();
    model["expectations"] = serde_json::json!([
        { "id": "rate", "text": "model.throughput_per_hour last 1h >= 200/h", "scenarios": ["Short"] },
        { "id": "failed", "text": "Station 2.failed_share since start = 0%", "scenarios": ["Short"] },
        { "id": "lead", "text": "Drain.lead_time_s always <= 1min", "scenarios": ["Short"] }
    ]);
    model["scenarios"] = short();
    let path = models.0.join("expected.json");
    std::fs::write(&path, model.to_string()).unwrap();
    path
}

#[test]
fn a_single_run_in_a_scenario_prints_the_verdict_of_each_expectation_counting_in_it() {
    let models = Models::new("expectations-single");
    let path = demo_with_expectations(&models);
    let output = crabsim(&["--model", path.to_str().unwrap(), "--scenario", "Short"]);
    assert!(output.status.success(), "a verdict isn't a failure: {output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("seed 0, in the scenario \"Short\", for 04:00:00"), "{printed}");
    let verdict = |id: &str| printed.lines().find(|line| line.starts_with(&format!("{id} "))).unwrap_or_else(|| panic!("no {id}: {printed}")).to_string();
    assert!(verdict("rate").contains(" met "), "{printed}");
    assert!(verdict("failed").contains(" met "), "no failures without breakdowns: {printed}");
    assert!(verdict("lead").contains("not met") && verdict("lead").contains("first broken at"), "{printed}");
    // Without a scenario it says where they are judged, and judges none.
    let plain = stdout(&crabsim(&["--model", path.to_str().unwrap(), "--length", "1:00:00"]));
    assert!(plain.contains("Its expectations are judged in a scenario: give --scenario with one of \"Short\"") && !plain.contains("not met"), "{plain}");
    let unknown = crabsim(&["--model", path.to_str().unwrap(), "--scenario", "Long"]);
    assert!(!unknown.status.success() && stderr(&unknown).contains("it has \"Short\""), "{unknown:?}");
}

#[test]
fn a_single_run_watches_which_mus_an_object_takes_and_names_the_first_that_broke_it() {
    let models = Models::new("expectations-entry");
    let mut model: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(demo_file()).unwrap()).unwrap();
    model["classes"].as_array_mut().unwrap().push(serde_json::json!({ "name": "Box", "parent": "MU", "attributes": { "length": 1 } }));
    model["expectations"] = serde_json::json!([
        { "id": "boxes", "text": "every Station.class always in Box", "scenarios": ["Short"] },
        { "id": "any", "text": "Drain.class always in MU", "scenarios": ["Short"] }
    ]);
    model["scenarios"] = short();
    let path = models.0.join("entry.json");
    std::fs::write(&path, model.to_string()).unwrap();
    let output = crabsim(&["--model", path.to_str().unwrap(), "--scenario", "Short"]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    let verdict = |id: &str| printed.lines().find(|line| line.starts_with(&format!("{id} "))).unwrap_or_else(|| panic!("no {id}: {printed}")).to_string();
    // The demo's MUs are the built-in MU, no Box among them.
    assert!(verdict("boxes").contains("not met") && verdict("boxes").contains("(class MU, step none)"), "{printed}");
    assert!(verdict("any").contains(" met ") && verdict("any").contains("0 MUs broke it"), "{printed}");
}

#[test]
fn run_takes_an_experiment_in_a_scenario_and_figures_lists_the_vocabulary() {
    let models = Models::new("expectations-run");
    demo_with_expectations(&models);
    let output = crabsim(&["run", "--models", models.arg(), "--model", "expected.json", "--scenario", "Short"]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("1 observation of 04:00:00"), "one observation without randomness: {printed}");
    assert!(printed.contains("Expectations\n"), "{printed}");
    assert!(printed.lines().any(|line| line.starts_with("failed ") && line.contains(" met ")), "{printed}");
    let figures = stdout(&crabsim(&["figures", "--models", models.arg(), "--of", "Drain"]));
    assert!(figures.lines().any(|line| line.starts_with("throughput_per_hour") && line.contains("per hour")), "{figures}");
    assert!(!figures.contains("switching_share"), "only a Drain's: {figures}");
}

#[test]
fn syntax_prints_the_form_of_a_kind_of_line_with_examples() {
    let models = Models::new("syntax");
    let output = crabsim(&["syntax", "--models", models.arg(), "entering_mu"]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("<instance or class>.entering_mu.<class|step|orientation|lead_time_s|load[.<MU class>]|<attribute>>"), "{printed}");
    assert!(printed.lines().any(|line| line.trim_start().starts_with("Weld 1.entering_mu.class = Frame")), "{printed}");
    let refused = crabsim(&["syntax", "--models", models.arg(), "colour"]);
    assert!(!refused.status.success(), "{refused:?}");
}

fn json_out(output: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| panic!("not JSON ({error}): {output:?}"))
}

#[test]
fn operations_lists_every_operation_and_gives_one_in_full() {
    let listed = stdout(&crabsim(&["operations"]));
    assert!(listed.lines().any(|line| line.starts_with("get_status") && line.contains("read only")), "{listed}");
    assert!(listed.lines().any(|line| line.starts_with("take_model") && line.contains("user only")), "{listed}");
    let for_agents = stdout(&crabsim(&["operations", "--agent", "tester"]));
    assert!(!for_agents.contains("take_model"), "an agent isn't shown the user's own");
    let one = json_out(&crabsim(&["operations", "run_scenarios"]));
    assert_eq!(one["name"], "run_scenarios");
    assert!(one["input_schema"]["properties"]["names"].is_object(), "{one:#}");
    assert!(!crabsim(&["operations", "no_such"]).status.success());
}

#[test]
fn call_as_an_agent_keeps_its_identity_claims_and_refusals_from_one_command_to_the_next() {
    let models = Models::new("call");
    let call = |agent: Option<&str>, operation: &str, input: &str| {
        let mut args = vec!["call", "--models", models.arg()];
        if let Some(agent) = agent {
            args.extend(["--agent", agent]);
        }
        args.extend([operation, input]);
        crabsim(&args)
    };
    assert!(call(None, "adopt_model", r#"{"path": "demo.json"}"#).status.success());
    // An agent through the CLI needs a claim, as over MCP.
    let propose = r#"{"path": "demo.json", "words": "ship something", "drafts": [{"text": "model.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"]}]}"#;
    let refused = call(Some("tester"), "add_request", propose);
    assert!(!refused.status.success());
    assert_eq!(json_out(&refused)["kind"], "not_editor");
    let claimed = call(Some("tester"), "claim_model", r#"{"path": "demo.json", "goal": "try the CLI", "doing": "proposing"}"#);
    let agent = json_out(&claimed)["file"]["claim"]["agent"].clone();
    let edited = call(Some("tester"), "add_request", propose);
    assert!(edited.status.success(), "the claim lasts from one command to the next: {edited:?}");
    let editors = json_out(&call(Some("tester"), "get_editors", "{}"));
    assert_eq!(editors["you"], agent, "the same agent");
    // The user's own operations are refused to it, answering too, and so is writing an agreed line.
    assert!(!call(Some("tester"), "revoke_claim", r#"{"path": "demo.json"}"#).status.success());
    let answer = call(Some("tester"), "answer_request", r#"{"path": "demo.json", "request": "r1", "answer": "accept"}"#);
    assert!(stdout(&answer).contains("only for the user"), "{answer:?}");
    let agreed = call(Some("tester"), "add_expectations", r#"{"path": "demo.json", "expectations": [{"text": "model.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"]}]}"#);
    assert!(stdout(&agreed).contains("profile names it"), "{agreed:?}");
    // set_stream is the user's (spec issue 353, PR E4).
    let stream = call(Some("tester"), "set_stream", r#"{"path": "demo.json", "name": "Source", "stream": 40}"#);
    assert!(stdout(&stream).contains("only for the user"), "{stream:?}");
    // Its own change it may undo, in another command.
    let history = json_out(&call(Some("tester"), "get_history", r#"{"path": "demo.json"}"#));
    assert_eq!(history["entries"][0]["yours"], true, "{history:#}");
    // Releasing checks the model without breakdowns, and the command waits for that run.
    let released = json_out(&call(Some("tester"), "release_model", r#"{"path": "demo.json"}"#));
    let run = released["checks"][0]["run"].as_str().expect("a check").to_string();
    let status = json_out(&call(Some("tester"), "run_status", &format!(r#"{{"run": "{run}"}}"#)));
    assert_eq!(status["state"], "done", "{status:#}");
}

/// A picture goes into a file, named in the answer, rather than into the terminal.
#[test]
fn call_writes_a_drawn_model_into_a_file_and_says_where() {
    let models = Models::new("draw");
    std::fs::write(std::path::Path::new(models.arg()).join("demo.json"), std::fs::read_to_string(demo_file()).unwrap()).unwrap();
    let drawn = json_out(&crabsim(&["call", "--models", models.arg(), "draw_model", r#"{"path": "demo.json"}"#]));
    assert!(drawn.get("image").is_none(), "{drawn}");
    let file = std::fs::read(drawn["file"].as_str().unwrap()).unwrap();
    assert!(file.starts_with(b"\x89PNG"), "{drawn}");
}

#[test]
fn the_user_sees_the_status_answers_and_checks() {
    let models = Models::new("answer");
    assert!(crabsim(&["adopt", "--models", models.arg(), "demo.json"]).status.success());
    let agent = |operation: &str, input: &str| crabsim(&["call", "--models", models.arg(), "--agent", "tester", operation, input]);
    agent("claim_model", r#"{"path": "demo.json", "goal": "agree", "doing": "proposing"}"#);
    let proposed = agent("add_request", r#"{"path": "demo.json", "words": "ship something", "drafts": [{"id": "out", "text": "model.throughput_per_hour since start >= 0.5/h", "scenarios": ["Without breakdowns"]}]}"#);
    assert!(proposed.status.success(), "{proposed:?}");
    let status = stdout(&crabsim(&["status", "--models", models.arg(), "demo.json"]));
    assert!(status.starts_with("demo.json: nothing agreed yet"), "{status}");
    assert!(status.contains("r1  waiting for the user  out"), "{status}");
    assert!(status.contains("Drafts\n"), "{status}");
    let asked = crabsim(&["answer", "--models", models.arg(), "demo.json", "r1", "ask-for-changes"]);
    assert!(!asked.status.success(), "asking for changes says which");
    let asked = crabsim(&["answer", "--models", models.arg(), "demo.json", "r1", "ask-for-changes", "--comment", "one an hour"]);
    assert!(asked.status.success(), "the user answers past the agent's claim: {asked:?}");
    let status = stdout(&crabsim(&["status", "--models", models.arg(), "demo.json"]));
    assert!(status.contains("waiting for the agent") && status.contains("user said ask for changes: one an hour"), "{status}");
    let revised = agent("set_draft", r#"{"path": "demo.json", "request": "r1", "id": "out", "draft": {"text": "model.throughput_per_hour since start >= 1/h"}}"#);
    assert!(revised.status.success(), "the answer doesn't refuse the agent's change: {revised:?}");
    let accepted = crabsim(&["answer", "--models", models.arg(), "demo.json", "r1", "accept"]);
    assert!(accepted.status.success(), "{accepted:?}");
    assert!(stdout(&accepted).starts_with("Accepted r1 in demo.json: out agreed"), "{accepted:?}");
    assert!(!crabsim(&["accept", "--models", models.arg(), "demo.json", "r1"]).status.success(), "`accept` became `answer`");
    let checked = crabsim(&["check", "--models", models.arg(), "demo.json"]);
    assert!(checked.status.success(), "{checked:?}");
    let printed = stdout(&checked);
    assert!(printed.starts_with("demo.json: 1 of 1 scenario met"), "{printed}");
    assert!(printed.lines().any(|line| line.starts_with("out  r1") && line.contains("Without breakdowns  met")), "{printed}");
}

#[test]
fn the_status_gives_a_layout_rule_a_row_and_a_check_fails_on_one_not_met() {
    let models = Models::new("layout-rule");
    assert!(crabsim(&["adopt", "--models", models.arg(), "demo.json"]).status.success());
    let user = |operation: &str, input: &str| crabsim(&["call", "--models", models.arg(), operation, input]);
    let agreed = user("add_expectations", r#"{"path": "demo.json", "expectations": [{"id": "line", "text": "model.curves = 0"}, {"id": "out", "text": "model.throughput_per_hour since start >= 1/h", "scenarios": ["Without breakdowns"]}]}"#);
    assert!(agreed.status.success(), "{agreed:?}");
    let row = |printed: &str, starts: &str, holds: &str| printed.lines().any(|line| line.starts_with(starts) && line.contains(holds));
    let checked = crabsim(&["check", "--models", models.arg(), "demo.json"]);
    assert!(checked.status.success(), "{checked:?}");
    let printed = stdout(&checked);
    assert!(printed.starts_with("demo.json: 1 of 1 scenario met, 1 of 1 layout rule met"), "{printed}");
    assert!(row(&printed, "line  ", "layout rule         met"), "{printed}");
    let tight = user("set_expectation", r#"{"path": "demo.json", "id": "line", "text": "model.curves >= 1"}"#);
    assert!(tight.status.success(), "{tight:?}");
    let checked = crabsim(&["check", "--models", models.arg(), "demo.json"]);
    assert!(!checked.status.success(), "{checked:?}");
    assert!(row(&stdout(&checked), "line  ", "not met"), "{checked:?}");
    // Asked for one scenario, only that one is judged.
    let one = crabsim(&["check", "--models", models.arg(), "demo.json", "--scenario", "Without breakdowns"]);
    assert!(one.status.success(), "{one:?}");
}

#[test]
fn the_status_says_which_expectation_cant_be_met_before_anything_runs() {
    let models = Models::new("bounds");
    assert!(crabsim(&["adopt", "--models", models.arg(), "demo.json"]).status.success());
    let agent = |operation: &str, input: &str| crabsim(&["call", "--models", models.arg(), "--agent", "tester", operation, input]);
    agent("claim_model", r#"{"path": "demo.json", "goal": "agree", "doing": "proposing"}"#);
    let proposed = agent("add_request", r#"{"path": "demo.json", "reason": "a test", "drafts": [{"id": "fast", "text": "model.throughput_per_hour since start >= 100000/h", "scenarios": ["Without breakdowns"]}]}"#);
    assert!(proposed.status.success(), "{proposed:?}");
    let status = stdout(&crabsim(&["status", "--models", models.arg(), "demo.json"]));
    assert!(status.contains("it can't be met: at most"), "{status}");
    assert!(status.contains("Next: crabsim works out that fast, which r1 proposes, can't be met as the model is"), "{status}");
}

// ---------- In an agent's shell (ADR 0033) ----------

fn json_of(output: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| panic!("{error}: {}", stdout(output)))
}

/// A folder whose demo crabsim saved, so changing it needs only a claim.
fn adopted(name: &str) -> Models {
    let models = Models::new(name);
    assert!(crabsim(&["adopt", "--models", models.arg(), "demo.json"]).status.success());
    models
}

#[test]
fn in_an_agents_shell_the_cli_acts_as_that_agent() {
    let models = adopted("shell-agent");
    for vars in [&[("CLAUDECODE", "1")][..], &[("CRABSIM_AGENT", "copilot")][..]] {
        // Without a claim, an agent's change is refused where the user's goes through.
        let edited = in_agents_shell(vars, &["edit", "--models", models.arg(), "demo.json", SLOWER]);
        assert!(!edited.status.success(), "{vars:?}: {edited:?}");
        assert!(stderr(&edited).contains("claim"), "{vars:?}: {}", stderr(&edited));
    }
    let claimed = in_agents_shell(&[("CRABSIM_AGENT", "copilot")], &["call", "--models", models.arg(), "claim_model", r#"{"path": "demo.json", "goal": "try", "doing": "trying"}"#]);
    assert!(claimed.status.success(), "{claimed:?}");
    let catalogue = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Cli)).unwrap();
    let editors = catalogue.call("get_editors", serde_json::json!({ "path": "demo.json" })).unwrap();
    assert!(editors.to_string().contains("copilot"), "the claim is copilot's: {editors}");
}

#[test]
fn as_user_makes_the_cli_the_user_in_an_agents_shell() {
    let models = adopted("shell-as-user");
    let edited = binary().env("CLAUDECODE", "1").args(["edit", "--models", models.arg(), "demo.json", "-", "--as-user"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let edited = {
        use std::io::Write;
        let mut edited = edited;
        edited.stdin.take().unwrap().write_all(SLOWER.as_bytes()).unwrap();
        edited.wait_with_output().unwrap()
    };
    assert!(edited.status.success(), "{edited:?}");
    // The user's own operations are refused to the agent, saying how a person acts as the user.
    let editors = in_agents_shell(&[("CLAUDECODE", "1")], &["editors", "block", "--models", models.arg(), "someone"]);
    assert!(!editors.status.success());
    assert!(stderr(&editors).contains("--as-user"), "{}", stderr(&editors));
}

#[test]
fn the_cli_is_one_agent_with_the_mcp_process_of_its_name() {
    let models = adopted("shell-joined");
    let mcp = agent(&models);
    mcp.set_client_name("claude-code");
    mcp.call("claim_model", serde_json::json!({ "path": "demo.json", "goal": "a faster line", "doing": "tuning" })).unwrap();
    // The claim is the MCP process's, and the CLI shares it.
    let edited = in_agents_shell(&[("CLAUDECODE", "1")], &["call", "--models", models.arg(), "set_instance_values", &format!(r#"{{"path": "demo.json", {SLOWER_VALUES}}}"#)]);
    assert!(edited.status.success(), "{edited:?}");
    let history = mcp.call("get_history", serde_json::json!({ "path": "demo.json" })).unwrap();
    let authors: Vec<String> = history["entries"].as_array().unwrap().iter().map(|change| change["author"].to_string()).collect();
    assert!(authors.first().is_some_and(|by| by.contains("claude-code")), "{history}");
    // The MCP agent undoes the change as its own.
    mcp.call("undo_model", serde_json::json!({ "path": "demo.json" })).unwrap_or_else(|error| panic!("the change is the MCP agent's own: {error}"));

    // With two processes of the name, the CLI is an agent of its own, without the claim.
    let second = agent(&models);
    second.set_client_name("claude-code");
    let refused = in_agents_shell(&[("CLAUDECODE", "1")], &["call", "--models", models.arg(), "set_instance_values", &format!(r#"{{"path": "demo.json", {SLOWER_VALUES}}}"#)]);
    assert!(!refused.status.success(), "{refused:?}");
    assert_ne!(json_of(&refused)["kind"], "invalid_input", "refused for the claim: {}", stdout(&refused));
}

/// `crabsim skills` lists the skills an agent can have and copies them where harnesses started in
/// the models folder look for them, as crabsim's copies (ADR 0035).
#[test]
fn skills_are_listed_and_installed_for_harnesses_started_by_hand() {
    let models = Models::new("skills");
    let home = models.0.join("home");
    let skills = |args: &[&str]| binary().env("CRABSIM_HOME", &home).args(args).output().expect("the binary runs");
    let listed = skills(&["skills", "list", "--models", models.arg()]);
    assert!(listed.status.success(), "{listed:?}");
    assert!(stdout(&listed).contains("agree-and-check  (crabsim's)") && stdout(&listed).contains("scripted-models"), "{}", stdout(&listed));
    let installed = skills(&["skills", "install", "--models", models.arg()]);
    assert!(installed.status.success(), "{installed:?}");
    for folder in [".claude/skills", ".agents/skills"] {
        let skill = models.0.join(folder).join("agree-and-check");
        assert!(skill.join("SKILL.md").is_file() && skill.join(".crabsim-copy").is_file(), "{}", stdout(&installed));
    }
    let outside = skills(&["skills", "install", "--models", models.arg(), "--into", "../elsewhere"]);
    assert!(!outside.status.success(), "only inside the models folder");
}

#[test]
fn debug_stops_before_a_hook_and_takes_one_letter_commands() {
    let folder = folder_with_code("debug");
    let input = "t {\"n\": 1, \"left\": \"Right\", \"right\": \"Left\"}\ns\n\nb hook=timer\nq\n";
    let output = crabsim_with_stdin(&["debug", "--models", folder.to_str().unwrap(), "every-nth.json", "--break", "object=Fork,call=3"], input);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("stopped before routing.every_nth (distribution) at Fork"), "{printed}");
    assert!(printed.contains("will routing.every_nth"), "{printed}");
    assert!(printed.contains("answer to Left"), "the third MU goes left: {printed}");
    assert!(printed.contains("tried routing.every_nth") && printed.contains("answer to Right"), "{printed}");
    assert!(printed.contains("01:00:00  stopped before routing.report (timer)"), "{printed}");
    assert!(printed.contains("does call again after 01:00:00 with 0"), "{printed}");
}

#[test]
fn debug_stops_at_one_observer_row_and_says_what_changed() {
    let folder = folder_with_code("debug-row");
    let file = folder.join("every-nth.json");
    let mut model: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let left = model["instances"].as_array_mut().unwrap().iter_mut().find(|instance| instance["name"] == "Left").unwrap();
    left["attributes"]["on_change"] = serde_json::json!({ "idle": { "function": "routing.watch" }, "busy": { "function": "routing.watch" } });
    std::fs::write(&file, model.to_string()).unwrap();
    let output = crabsim_with_stdin(&["debug", "--models", folder.to_str().unwrap(), "every-nth.json", "--break", "object=Left,on_change=busy"], "q\n");
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains("stopped before routing.watch (on_change) at Left"), "{printed}");
    assert!(printed.contains("busy changed from false to true"), "{printed}");
}

#[test]
fn debug_stops_at_a_line_and_shows_the_source_stack_and_variables() {
    let folder = folder_with_code("debug-lines");
    let repository = crabsim_code::testing::repository();
    std::fs::copy(crabsim_code::testing::routing_debug(), folder.join("code/routing.wasm")).unwrap();
    std::fs::create_dir_all(folder.join("code/routing/src")).unwrap();
    std::fs::copy(repository.join("code-examples/routing/src/lib.rs"), folder.join("code/routing/src/lib.rs")).unwrap();
    let source = std::fs::read_to_string(repository.join("code-examples/routing/src/lib.rs")).unwrap();
    let line = source.lines().position(|line| line.contains("Answer::Successor(if count % n == 0")).unwrap() + 1;
    let output = crabsim_with_stdin(&["debug", "--models", folder.to_str().unwrap(), "every-nth.json", "--break", &format!("lib.rs:{line}")], "c\ns\nq\n");
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert!(printed.contains(&format!("stopped in routing.every_nth at routing:src/lib.rs:{line} (distribution)")), "{printed}");
    assert!(printed.contains(&format!(">{line:>4}  ")), "the line marked in its source: {printed}");
    assert!(printed.contains("in routing::every_nth::body at src/lib.rs"), "{printed}");
    assert!(printed.contains("count: i64 = 2"), "the second call's count: {printed}");
}
