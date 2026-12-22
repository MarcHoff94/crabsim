//! What the catalogue's tests share: a models folder of their own, removed afterwards, and calls
//! through the catalogue as JSON, the way an agent makes them.

#![allow(dead_code)]

use crabsim_catalogue::{Catalogue, OperationError, Settings, Source};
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

/// A models folder and a catalogue on it, opened as the user, who changes models without a claim.
/// `Setup::agent` opens it as an agent instead, which must claim a model before changing it.
pub struct Setup {
    pub folder: TempFolder,
    pub catalogue: Catalogue,
}

impl Setup {
    /// The catalogue as an agent, as `crabsim-mcp` opens it.
    pub fn agent(name: &str) -> Setup {
        let folder = TempFolder::new(name);
        let catalogue = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).expect("an empty folder opens");
        Setup { folder, catalogue }
    }

    pub fn new(name: &str) -> Setup {
        let folder = TempFolder::new(name);
        let catalogue = Catalogue::open(Settings::new(&folder.path, Source::Cli)).expect("an empty folder opens");
        Setup { folder, catalogue }
    }

    /// Calls an operation that must succeed, and checks its output against the operation's own
    /// output schema, which an MCP client checks too and throws away a result that breaks it.
    pub fn ok(&self, name: &str, input: Value) -> Value {
        let output = call(&self.catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
        assert_fits_its_schema(&self.catalogue, name, &output);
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

/// Panics unless `output` fits the output schema `name` publishes, but for an agent's edit_model
/// batch, which `call` made by other operations, each checked.
pub fn assert_fits_unless_edited(catalogue: &Catalogue, name: &str, output: &Value) {
    if name != "edit_model" || catalogue.source().is_user() {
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
        let folder = TempFolder::new(name);
        let mut settings = Settings::new(&folder.path, Source::Cli);
        settings.threads = Some(threads);
        let catalogue = Catalogue::open(settings).expect("an empty folder opens");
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

/// The models the job tests run, written into a models folder.
pub fn write_models(folder: &TempFolder) {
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
        "start_run" | "check_stage" if !catalogue.source().is_user() && input["quick"] != json!(true) => {
            let path = input.get("model").or_else(|| input.get("path")).cloned().unwrap_or_default();
            let _ = catalogue.call("validate_model", json!({ "path": path }));
            catalogue.call(name, input)
        }
        name => catalogue.call(name, input),
    }
}

/// Makes edit_model's batch `input` (`path`, `changes`, `expected_hash`) as its caller may: the
/// user through edit_model, an agent, which isn't offered it since spec issue 353's PR E4, through
/// the change operations, one call a change in order, each expecting the hash the last gave and
/// stopping at the first refused. The answer is the last call's, `changed` and edit_model's
/// `changes` counting them all.
pub fn edit(catalogue: &Catalogue, input: Value) -> Result<Value, OperationError> {
    if catalogue.source().is_user() {
        return catalogue.call("edit_model", input);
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

/// The change operation making edit_model's `change`, and its input but for `path`.
pub fn as_operation(change: &Value) -> Result<(&'static str, Map<String, Value>), OperationError> {
    let mut fields = change.as_object().cloned().unwrap_or_default();
    let kind = fields.remove("change").and_then(|kind| kind.as_str().map(str::to_string)).unwrap_or_default();
    let take = |fields: &mut Map<String, Value>, name: &str| fields.remove(name).unwrap_or(Value::Null);
    let one = |field: &str, item: Map<String, Value>| Map::from_iter([(field.to_string(), json!([item]))]);
    let target_value = |fields: &mut Map<String, Value>, value: Value| {
        let target = take(fields, "target");
        let attribute = take(fields, "attribute");
        let (name, object) = match (target.get("instance"), target.get("class")) {
            (Some(instance), _) => ("set_instance_values", instance.clone()),
            (_, class) => ("set_class_values", class.cloned().unwrap_or_default()),
        };
        (name, Map::from_iter([("values".to_string(), json!([{ "name": object, "attribute": attribute, "value": value }]))]))
    };
    Ok(match kind.as_str() {
        "add_instance" => ("add_instances", one("instances", fields)),
        "remove_instance" => ("remove_instances", Map::from_iter([("names".to_string(), json!([take(&mut fields, "name")]))])),
        "rename_instance" => ("rename_instance", fields),
        "move_instance" => ("move_instances", one("moves", fields)),
        "set_class" => ("change_class", one("instances", fields)),
        "duplicate_instance" => {
            let copy_of = take(&mut fields, "name");
            let name = take(&mut fields, "to");
            fields.insert("name".to_string(), name);
            fields.insert("copy_of".to_string(), copy_of);
            ("add_instances", one("instances", fields))
        }
        "connect" => ("connect", one("connections", fields)),
        "disconnect" => ("disconnect", one("connections", fields)),
        "set_connection" => ("set_connection", fields),
        "add_class" => ("add_classes", one("classes", fields)),
        "remove_class" => {
            let mut call = Map::from_iter([("names".to_string(), json!([take(&mut fields, "name")]))]);
            if let Some(delete) = fields.remove("delete_dependents") {
                call.insert("delete_dependents".to_string(), delete);
            }
            ("remove_classes", call)
        }
        "rename_class" => ("rename_class", fields),
        "set_parent" => ("set_parent", one("classes", fields)),
        "duplicate_class" => ("add_classes", one("classes", Map::from_iter([("name".to_string(), take(&mut fields, "to")), ("copy_of".to_string(), take(&mut fields, "name"))]))),
        "add_folder" => ("add_folder", fields),
        "remove_folder" => ("remove_classes", Map::from_iter([("names".to_string(), json!([take(&mut fields, "folder")]))])),
        "rename_folder" => ("rename_class", Map::from_iter([("name".to_string(), take(&mut fields, "folder")), ("to".to_string(), take(&mut fields, "to"))])),
        "copy_library_class" => {
            let copy_of = take(&mut fields, "name");
            let name = copy_of.as_str().and_then(|path| path.split_once('/')).map_or(copy_of.clone(), |(_, inside)| json!(inside));
            ("add_classes", one("classes", Map::from_iter([("name".to_string(), name), ("copy_of".to_string(), copy_of)])))
        }
        "set_attribute" => {
            let value = take(&mut fields, "value");
            target_value(&mut fields, value)
        }
        "restore_inheritance" => target_value(&mut fields, Value::Null),
        "set_model_description" => ("set_model_description", Map::from_iter([("description".to_string(), json!(fields.remove("description").and_then(|text| text.as_str().map(str::to_string)).unwrap_or_default()))])),
        "set_stream" => ("set_stream", fields),
        "add_expectation" => ("add_expectations", one("expectations", fields)),
        "set_expectation" => ("set_expectation", fields),
        "remove_expectation" => ("remove_expectations", Map::from_iter([("ids".to_string(), json!([take(&mut fields, "id")]))])),
        "add_request" => ("add_request", fields),
        "set_request" => ("revise_request", fields),
        "remove_request" => ("withdraw_request", fields),
        "add_draft" => {
            let request = take(&mut fields, "request");
            ("add_draft", Map::from_iter([("request".to_string(), request), ("draft".to_string(), Value::Object(fields))]))
        }
        "set_draft" => {
            let mut call = Map::new();
            for name in ["request", "id", "was"] {
                if let Some(value) = fields.remove(name) {
                    call.insert(name.to_string(), value);
                }
            }
            call.insert("draft".to_string(), Value::Object(fields));
            ("set_draft", call)
        }
        "remove_draft" => ("remove_draft", fields),
        "set_stage_settings" => ("set_stage_settings", fields),
        other => return Err(OperationError::invalid_input(format!("no change operation makes `{other}`"))),
    })
}
