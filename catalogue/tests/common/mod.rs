//! What the catalogue's tests share: a crabsim file of their own in a folder, removed afterwards, and
//! calls through the catalogue as JSON, the way an agent makes them.

#![allow(dead_code)]

use crabsim_catalogue::{for_tests, Catalogue, OperationError, Settings, Source};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A version 2 model from `model`, whose instances may list their `successors` for short: they
/// become connections, each successor's exit its place in the list and each object's entrances
/// numbered in the order connections come.
pub fn connected(mut model: Value) -> Value {
    let mut connections = Vec::new();
    let mut entrances: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for instance in model["instances"].as_array_mut().into_iter().flatten() {
        let Some(fields) = instance.as_object_mut() else { continue };
        let Some(Value::Array(successors)) = fields.remove("successors") else { continue };
        let from = fields["name"].clone();
        for (place, to) in successors.into_iter().enumerate() {
            let entrance = entrances.entry(to.as_str().unwrap_or_default().to_string()).or_default();
            *entrance += 1;
            connections.push(serde_json::json!({ "from": from, "to": to, "exit": place + 1, "entrance": *entrance }));
        }
    }
    model["format_version"] = serde_json::json!(2);
    if !connections.is_empty() {
        model["connections"] = Value::Array(connections);
    }
    model
}

/// As `connected`, for a model written as text.
pub fn connected_text(text: &str) -> String {
    connected(serde_json::from_str(text).expect("JSON")).to_string()
}

/// A folder of its own under the system's temporary folder, removed when dropped.
pub struct TempFolder {
    pub path: PathBuf,
}

impl TempFolder {
    pub fn new(name: &str) -> TempFolder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let unique = format!("crabsim-catalogue-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempFolder { path }
    }

    pub fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }

    pub fn write(&self, relative: &str, text: &str) {
        let path = self.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.join(relative)).unwrap()
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// An empty crabsim file in a folder of its own, with a crabsim home beside it, so nothing of a test
/// reaches the computer's own. `write` and `read` are of the files in the crabsim file, `write_beside`,
/// `read_beside` and `join` of those beside it, where CSV files and exports lie.
pub struct TempProject {
    folder: TempFolder,
    home: PathBuf,
}

impl std::ops::Deref for TempProject {
    type Target = TempFolder;

    fn deref(&self) -> &TempFolder {
        &self.folder
    }
}

impl TempProject {
    pub fn new(name: &str) -> TempProject {
        let folder = TempFolder::new(name);
        let home = folder.join("home");
        TempProject::made(folder, home)
    }

    /// With crabsim's `home` elsewhere, such as one with libraries installed.
    pub fn with_home(name: &str, home: &TempFolder) -> TempProject {
        TempProject::made(TempFolder::new(name), home.path.clone())
    }

    fn made(folder: TempFolder, home: PathBuf) -> TempProject {
        let project = TempProject { folder, home };
        crabsim_catalogue::make_file(&project.file()).unwrap();
        project
    }

    /// The crabsim file.
    pub fn file(&self) -> PathBuf {
        self.join("project.crabsim")
    }

    /// The crabsim home whoever opens it with `settings` has.
    pub fn home(&self) -> PathBuf {
        self.home.clone()
    }

    /// crabsim's own folder for the file in that home, which operations call `.crabsim`.
    pub fn work(&self) -> PathBuf {
        for_tests::work(&self.file(), &self.home())
    }

    pub fn settings(&self, source: Source) -> Settings {
        let mut settings = Settings::new(self.file(), source);
        settings.home = Some(self.home());
        settings
    }

    pub fn open(&self, source: Source) -> Catalogue {
        Catalogue::open(self.settings(source)).expect("a crabsim file opens")
    }

    /// Puts a file into the crabsim file as it is, as no operation would.
    pub fn write(&self, path: &str, text: &str) {
        self.write_bytes(path, text.as_bytes());
    }

    pub fn write_bytes(&self, path: &str, bytes: &[u8]) {
        for_tests::put(&self.file(), &self.home(), path, bytes);
    }

    pub fn remove(&self, path: &str) {
        for_tests::remove(&self.file(), &self.home(), path);
    }

    pub fn read(&self, path: &str) -> String {
        String::from_utf8(self.read_bytes(path).unwrap_or_else(|| panic!("there is no {path}"))).unwrap()
    }

    pub fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        for_tests::read(&self.file(), &self.home(), path)
    }

    /// Whether the crabsim file holds a file or folder called `path`.
    pub fn has(&self, path: &str) -> bool {
        self.read_bytes(path).is_some() || !self.all_in(path).is_empty()
    }

    /// The paths of every file in the folder called `folder` in the crabsim file.
    pub fn all_in(&self, folder: &str) -> Vec<String> {
        for_tests::all_in(&self.file(), &self.home(), folder)
    }

    /// Puts a file into the drafts folder of the agent called `agent`.
    pub fn write_draft(&self, agent: &str, file: &str, text: &str) {
        let file = crabsim_catalogue::drafts_folder_in(&self.work(), agent).join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    pub fn write_beside(&self, relative: &str, text: &str) {
        self.folder.write(relative, text);
    }

    pub fn read_beside(&self, relative: &str) -> String {
        self.folder.read(relative)
    }
}

/// `setup`'s models and results as a crabsim of before the crabsim file left them, in a folder, its
/// results store taken back to an earlier version's tables by `older`, and a crabsim file made of
/// that folder, which upgrades them.
pub fn from_an_older_store(setup: Setup, older: impl FnOnce(&rusqlite::Connection)) -> Setup {
    let folder = TempFolder::new("older-store");
    let Setup { folder: project, catalogue } = setup;
    drop(catalogue);
    for_tests::leave_as_a_folder(&project.file(), &project.home(), &folder.path);
    folder.write(".crabsim/libraries-read-in", "");
    let store = rusqlite::Connection::open(folder.join(".crabsim").join(crabsim_catalogue::STORE_FILE)).unwrap();
    older(&store);
    drop(store);
    std::fs::remove_file(project.file()).unwrap();
    crabsim_catalogue::make_file_from_folder(&folder.path, None, &project.file(), &project.home()).unwrap();
    Setup { catalogue: project.open(Source::Cli), folder: project }
}

/// A crabsim file and a catalogue on it, opened as the user, who changes models without a claim.
/// `Setup::agent` opens it as an agent instead, which must claim a model before changing it.
pub struct Setup {
    pub folder: TempProject,
    pub catalogue: Catalogue,
}

impl Setup {
    /// The catalogue as an agent, as `crabsim-mcp` opens it.
    pub fn agent(name: &str) -> Setup {
        let folder = TempProject::new(name);
        let catalogue = folder.open(Source::Mcp);
        Setup { folder, catalogue }
    }

    pub fn new(name: &str) -> Setup {
        let folder = TempProject::new(name);
        let catalogue = folder.open(Source::Cli);
        Setup { folder, catalogue }
    }

    /// Calls an operation that must succeed, and checks its output against the operation's own
    /// output schema, which an MCP client checks too and throws away a result that breaks it.
    pub fn ok(&self, name: &str, input: Value) -> Value {
        let output = call(&self.catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
        assert_fits_unless_edited(&self.catalogue, name, &output);
        output
    }

    /// Calls an operation that must fail, giving its error as JSON, as an agent sees it.
    pub fn err(&self, name: &str, input: Value) -> Value {
        match call(&self.catalogue, name, input.clone()) {
            Ok(output) => panic!("{name} {input} should fail, but gave {output}"),
            Err(error) => error.to_json(),
        }
    }

    pub fn error(&self, name: &str, input: Value) -> OperationError {
        call(&self.catalogue, name, input).expect_err("should fail")
    }

    /// Makes edit_model's batch `input`, which must go through, as `edit` does.
    pub fn edits(&self, input: Value) -> Value {
        edit(&self.catalogue, input.clone()).unwrap_or_else(|error| panic!("edit {input} failed: {error}"))
    }

    /// Makes edit_model's batch `input`, which must be refused, as `edit` does, giving the error
    /// as JSON.
    pub fn edits_err(&self, input: Value) -> Value {
        match edit(&self.catalogue, input.clone()) {
            Ok(output) => panic!("edit {input} should fail, but gave {output}"),
            Err(error) => error.to_json(),
        }
    }
}

/// Panics unless `output` fits the output schema `name` publishes, but for edit_model's batch,
/// which `call` made by other operations, each checked.
pub fn assert_fits_unless_edited(catalogue: &Catalogue, name: &str, output: &Value) {
    if name != "edit_model" {
        assert_fits_its_schema(catalogue, name, output);
    }
}

/// Panics unless `output` fits the output schema `name` publishes.
pub fn assert_fits_its_schema(catalogue: &Catalogue, name: &str, output: &Value) {
    let operation = catalogue.operations().find(|operation| operation.name == name).unwrap_or_else(|| panic!("no operation {name}"));
    let validator = jsonschema::validator_for(&operation.output_schema).expect("an output schema is a valid JSON Schema");
    let problems: Vec<String> = validator.iter_errors(output).map(|error| format!("{} at {}", error, error.instance_path())).collect();
    assert!(problems.is_empty(), "{name}'s output breaks its own schema: {problems:?}
{output}");
}

/// The demo model's file text.
pub fn demo_text() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/demo.json")).unwrap()
}

/// The benchmark's large model: `copies` copies of the demo side by side, with unique names and
/// streams, 429 of them making 6,006 objects.
pub fn copies_of_the_demo(copies: usize) -> String {
    let demo = crabsim_model::load(&demo_text()).unwrap();
    let mut model = crabsim_model::Model { description: Some(format!("{copies} copies of the demo model")), classes: demo.classes.clone(), ..Default::default() };
    for copy in 0..copies {
        let rename = |name: &str| format!("Copy {copy}: {name}");
        for instance in &demo.instances {
            let mut instance = instance.clone();
            instance.name = rename(&instance.name);
            instance.stream = instance.stream.map(|stream| stream + 100 * copy as u64);
            if let Some(position) = &mut instance.position {
                position.y += 20.0 * copy as f64;
            }
            model.instances.push(instance);
        }
        for connection in &demo.connections {
            let mut connection = connection.clone();
            connection.from = rename(&connection.from);
            connection.to = rename(&connection.to);
            model.connections.push(connection);
        }
    }
    model.save()
}

/// A small valid model, in a form other than canonical.
pub const SMALL: &str = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

/// A model with three problems.
pub const BROKEN: &str = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"soon"}},
  {"name":"Out","class":"Drain","attributes":{"process_time":"10"}}],"connections":[
  {"from":"In","to":"Nowhere","exit":1,"entrance":1}]}"#;

impl Setup {
    /// A catalogue whose pool has `threads` threads.
    pub fn with_threads(name: &str, threads: usize) -> Setup {
        let folder = TempProject::new(name);
        let mut settings = folder.settings(Source::Cli);
        settings.threads = Some(threads);
        let catalogue = Catalogue::open(settings).expect("a crabsim file opens");
        Setup { folder, catalogue }
    }

    /// Starts a run, giving its id.
    pub fn start(&self, input: Value) -> String {
        self.ok("start_run", input)["run"].as_str().unwrap().to_string()
    }

    /// Polls a run until it has finished, failing the test rather than hanging if it never does.
    pub fn finished(&self, run: &str) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        loop {
            let status = self.ok("run_status", serde_json::json!({ "run": run }));
            if ["done", "failed", "cancelled"].contains(&status["state"].as_str().unwrap()) {
                return status;
            }
            assert!(std::time::Instant::now() < deadline, "{run} never finished: {status}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Each observation's figures for one object, from the store: observation, then statistic
    /// and value.
    pub fn stored(&self, run: &str, object: &str) -> std::collections::BTreeMap<u64, std::collections::BTreeMap<String, f64>> {
        let sql = format!("SELECT observation, statistic, value FROM statistics WHERE run = '{run}' AND object = '{object}'");
        let rows = self.ok("query_results", serde_json::json!({ "sql": sql }));
        let mut stored = std::collections::BTreeMap::<u64, std::collections::BTreeMap<String, f64>>::new();
        for row in rows["rows"].as_array().unwrap() {
            stored.entry(row[0].as_u64().unwrap()).or_default().insert(row[1].as_str().unwrap().to_string(), row[2].as_f64().unwrap());
        }
        stored
    }
}

/// An object's figures as an independent headless run gives them, for the statistics a test
/// compares.
pub fn headless_figures(statistics: &crabsim::ObjectStatistics) -> std::collections::BTreeMap<String, f64> {
    let mut figures = std::collections::BTreeMap::new();
    figures.insert("mus_in".to_string(), statistics.mus_in as f64);
    figures.insert("mus_out".to_string(), statistics.mus_out as f64);
    figures.insert("failures".to_string(), statistics.failures as f64);
    let measured = statistics.measured_time().as_millis() as f64;
    figures.insert("working_share".to_string(), statistics.time_busy.as_millis() as f64 / measured);
    figures.insert("blocked_share".to_string(), statistics.time_blocked.as_millis() as f64 / measured);
    figures.insert("failed_share".to_string(), statistics.time_failed.as_millis() as f64 / measured);
    if let Some(rate) = statistics.mus_per_hour() {
        figures.insert("throughput_per_hour".to_string(), rate);
    }
    if let Some(lead) = statistics.lead_time_mean() {
        figures.insert("mean_lead_time_s".to_string(), lead.as_secs_f64());
    }
    figures
}

/// The documented seed of observation `k`, written out again here: splitmix64(seed + k).
pub fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E3779B97F4A7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

/// The models the job tests run, put into a crabsim file.
pub fn write_models(folder: &TempProject) {
    folder.write("demo.json", &demo_text());
    folder.write("small.json", SMALL);
    folder.write("loop.json", LOOP);
    folder.write("long-line.json", &long_line());
    folder.write("wide-line.json", &wide_line());
}

/// 28 objects, more than a summary shows whole: a Source, 25 Stations in a row where W5, W12 and
/// W20 fail far more often than the rest, a slow last Station and a Drain.
pub fn wide_line() -> String {
    let mut instances = vec![r#"{"name":"In","class":"Source","successors":["W1"],"attributes":{"interval":"2"}}"#.to_string()];
    for n in 1..=25 {
        let next = if n == 25 { "Slow".to_string() } else { format!("W{}", n + 1) };
        let class = if [5, 12, 20].contains(&n) { "Weak" } else { "Sturdy" };
        instances.push(format!(r#"{{"name":"W{n}","class":"{class}","successors":["{next}"],"attributes":{{"process_time":"{}"}}}}"#, 1 + n % 3));
    }
    instances.push(r#"{"name":"Slow","class":"Station","successors":["Out"],"attributes":{"process_time":"9"}}"#.to_string());
    instances.push(r#"{"name":"Out","class":"Drain"}"#.to_string());
    let class = |name: &str, availability: f64| {
        format!(r#"{{"name":"{name}","parent":"Station","attributes":{{"failures":{{"availability":{availability},"repair_time":{{"erlang":{{"mean":"1:00","k":2}}}}}}}}}}"#)
    };
    connected_text(&format!(r#"{{"format_version":1,"classes":[{},{}],"instances":[{}]}}"#, class("Weak", 0.6), class("Sturdy", 0.97), instances.join(",")))
}

/// MUs pass a Gate that often fails, and an MU through it reaches two dummy Stations that pass
/// it back and forth for ever without time moving: a zero-time loop, which is a run error. So an
/// observation fails unless the Gate fails before its first MU is through, which depends on the
/// seed.
pub const LOOP: &str = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Gate","class":"Station","attributes":{"process_time":"10","failures":{"availability":0.2,"repair_time":{"erlang":{"mean":"1:00","k":1}}}}},
  {"name":"A","class":"Station"},
  {"name":"B","class":"Station"}],"connections":[
  {"from":"In","to":"Gate","exit":1,"entrance":1},
  {"from":"Gate","to":"A","exit":1,"entrance":1},
  {"from":"A","to":"B","exit":1,"entrance":1},
  {"from":"B","to":"A","exit":1,"entrance":2}]}"#;

/// A line of 16 Stations before a slow one, with failures on 12 of them, so more than 10 are
/// blocked and more than 10 fail, and a class of the model's own.
pub fn long_line() -> String {
    let mut instances = vec![r#"{"name":"In","class":"Source","successors":["S1"],"attributes":{"interval":"2"}}"#.to_string()];
    for n in 1..=16 {
        let next = if n == 16 { "Slow".to_string() } else { format!("S{}", n + 1) };
        let class = if n <= 12 { "Fragile" } else { "Station" };
        instances.push(format!(r#"{{"name":"S{n}","class":"{class}","successors":["{next}"],"attributes":{{"process_time":"{}"}}}}"#, 1 + n % 3));
    }
    instances.push(r#"{"name":"Slow","class":"Station","successors":["Out"],"attributes":{"process_time":"9"}}"#.to_string());
    instances.push(r#"{"name":"Out","class":"Drain"}"#.to_string());
    connected_text(&format!(
        r#"{{"format_version":1,"classes":[{{"name":"Fragile","parent":"Station","attributes":{{"failures":{{"availability":0.8,"repair_time":{{"erlang":{{"mean":"1:00","k":2}}}}}}}}}}],"instances":[{}]}}"#,
        instances.join(",")
    ))
}

/// Calls `name` as `catalogue.call` does, but edit_model's batch as `edit` makes it, and an
/// agent's run or check of a model as an agent makes it: after validate_model, which marks the
/// model (spec issue 353, PR E5), unless it is quick. `tests/validated.rs` tests the refusal.
pub fn call(catalogue: &Catalogue, name: &str, input: Value) -> Result<Value, OperationError> {
    match name {
        "edit_model" => edit(catalogue, input),
        "start_run" | "run_scenarios" if !catalogue.source().is_user() && input["quick"] != json!(true) => {
            let path = input.get("model").or_else(|| input.get("path")).cloned().unwrap_or_default();
            let _ = catalogue.call("validate_model", json!({ "path": path }));
            catalogue.call(name, input)
        }
        name => catalogue.call(name, input),
    }
}

/// Makes edit_model's batch `input` (`path`, `changes`, `expected_hash`), gone since spec issue
/// 353's PR E8, as its caller may: the user as one step through `call_together`, an agent through
/// the change operations, one call a change in order, each expecting the hash the last gave and
/// stopping at the first refused. The answer is the last call's, `changed` and edit_model's
/// `changes` counting them all.
pub fn edit(catalogue: &Catalogue, input: Value) -> Result<Value, OperationError> {
    if catalogue.source().is_user() {
        return together(catalogue, input);
    }
    let path = input["path"].clone();
    let mut expected = input.get("expected_hash").cloned().filter(|hash| !hash.is_null());
    let mut answer = Value::Null;
    let mut changed = 0;
    for change in input["changes"].as_array().expect("a batch lists its changes") {
        let (name, mut call) = as_operation(change)?;
        call.insert("path".to_string(), path.clone());
        if let Some(hash) = &expected {
            call.insert("expected_hash".to_string(), hash.clone());
        }
        answer = catalogue.call(name, Value::Object(call))?;
        assert_fits_its_schema(catalogue, name, &answer);
        changed += answer["changed"].as_u64().unwrap_or(1);
        expected = answer.get("file_hash").cloned();
    }
    if let Value::Object(fields) = &mut answer {
        fields.insert("changed".to_string(), json!(changed));
        fields.insert("changes".to_string(), json!(changed));
    }
    Ok(answer)
}

/// The user's batch as one step through `call_together`, as the window makes a gesture, a call
/// a change, refused if it adds a problem, `changes` counting them.
fn together(catalogue: &Catalogue, input: Value) -> Result<Value, OperationError> {
    let path = input["path"].as_str().expect("a batch names its path").to_string();
    let mut calls = Vec::new();
    for (place, change) in input["changes"].as_array().expect("a batch lists its changes").iter().enumerate() {
        let (name, mut call) = as_operation(change)?;
        call.insert("path".to_string(), json!(path));
        if place == 0 && let Some(hash) = input.get("expected_hash").filter(|hash| !hash.is_null()) {
            call.insert("expected_hash".to_string(), hash.clone());
        }
        calls.push((name.to_string(), Value::Object(call)));
    }
    let count = calls.len();
    // As the window makes it, keeping no new problems, as edit_model did.
    let before = catalogue.no_new_problems();
    catalogue.set_no_new_problems(true);
    let answer = catalogue.call_together(&path, calls);
    catalogue.set_no_new_problems(before);
    let mut answer = answer?;
    if let Value::Object(fields) = &mut answer {
        fields.insert("changes".to_string(), json!(count));
        fields.insert("path".to_string(), json!(path));
    }
    Ok(answer)
}

/// The change operation making edit_model's `change`, and its input but for `path`, as the
/// catalogue reads a recorded one (`recorded_call`).
/// A new line that names no scenario counts in the one a new model has without breakdowns, which
/// most tests mean.
pub fn as_operation(change: &Value) -> Result<(&'static str, Map<String, Value>), OperationError> {
    let mut change = change.clone();
    let counted = |line: &mut Value| {
        if line.get("text").is_some() && ["scenarios", "replaces", "removes"].iter().all(|field| line.get(field).is_none()) {
            line["scenarios"] = json!(["Without breakdowns"]);
        }
    };
    match change["change"].as_str() {
        Some("add_expectation" | "add_draft") => counted(&mut change),
        Some("add_request") => change["drafts"].as_array_mut().into_iter().flatten().for_each(counted),
        _ => {}
    }
    let change = &change;
    let (name, call) = crabsim_catalogue::recorded_call(change).ok_or_else(|| OperationError::invalid_input(format!("no change operation makes `{}`", change["change"])))?;
    let Value::Object(mut call) = call else { unreachable!("a call's input is an object") };
    call.remove("path");
    Ok((name, call))
}
