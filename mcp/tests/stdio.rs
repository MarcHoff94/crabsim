//! The MCP server end to end: its binary spoken to over stdio as a harness does, with JSON-RPC
//! written out by hand, so the test doesn't share the server's MCP library.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// A models folder of its own, removed afterwards.
struct Models(std::path::PathBuf);

impl Models {
    fn new(name: &str) -> Models {
        let path = std::env::temp_dir().join(format!("crabsim-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Models(path)
    }

    /// crabsim's own folder for the server, beside the models folder, so the user's own
    /// switches don't reach the tests.
    fn home(&self) -> std::path::PathBuf {
        self.0.with_file_name(format!("{}-home", self.0.file_name().unwrap().to_string_lossy()))
    }

    /// Switches `list_libraries` on for agents, as the user does in Settings.
    fn switch_on_listing(&self) {
        let mut settings = crabsim_catalogue::Settings::new(&self.0, crabsim_catalogue::Source::Cli);
        settings.home = Some(self.home());
        let user = crabsim_catalogue::Catalogue::open(settings).unwrap();
        user.call("switch_operation", json!({ "operation": "list_libraries", "on": true })).unwrap();
    }
}

impl Drop for Models {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_dir_all(self.home());
    }
}

/// The server, with its replies read on a thread of their own, so a server that stops answering
/// fails the test instead of hanging it.
struct Server {
    child: Child,
    input: ChildStdin,
    replies: Receiver<Value>,
    next_id: u64,
    /// For a client that never sends `initialize`, as Claude Code since 2.1.317 (MCP 2026-07-28):
    /// the `_meta` it sends with every request, naming itself there.
    meta: Option<Value>,
}

impl Server {
    /// A client that connects with `initialize`, named `crabsim-test`.
    fn start(models: &Models) -> Server {
        let mut server = Server::spawn(models);
        let initialised = server.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }),
        );
        assert_eq!(initialised["serverInfo"]["name"], "crabsim", "{initialised}");
        assert!(initialised["capabilities"]["tools"].is_object(), "{initialised}");
        let instructions = initialised["instructions"].as_str().unwrap_or_default();
        assert!(instructions.contains("get_status") && instructions.contains("add_request"), "the first message is given: {instructions}");
        assert!(instructions.chars().count() <= 2048, "within what Claude Code shows: {}", instructions.chars().count());
        // The model file format as a file an agent searches without a call (issue 58).
        let index = std::fs::canonicalize(&models.0).unwrap().join(".crabsim").join("format").join("index.md");
        assert!(index.is_file() && instructions.contains(".crabsim/format/index.md"), "the format's index is a file the instructions name: {instructions}");
        let tables = std::fs::canonicalize(&models.0).unwrap().join(".crabsim").join("results-tables.md");
        assert!(tables.is_file() && instructions.contains("results-tables.md"), "the results store's tables are a file the instructions name: {instructions}");
        // Its own drafts folder, by the name it gave, and how to use it (spec issue 251).
        let drafts = std::fs::canonicalize(&models.0).unwrap().join(".crabsim").join("drafts").join("crabsim-test");
        assert!(instructions.contains(&format!("Your drafts folder is {}:", drafts.display())), "{instructions}");
        assert!(drafts.is_dir(), "made as the name became known");
        assert!(instructions.contains("never in a scratch copy") && instructions.contains("`file`"), "{instructions}");
        // crabsim's defaults, to read and copy (ADR 0035).
        let defaults = std::fs::canonicalize(&models.0).unwrap().join(".crabsim").join("defaults").join("first-message.md");
        assert!(defaults.is_file(), "crabsim's first message is written into .crabsim/defaults");
        server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        server
    }

    /// A client that never sends `initialize` but names itself in every request's `_meta`, as
    /// Claude Code 2.1.317 does.
    fn start_without_initialize(models: &Models, client: &str) -> Server {
        let mut server = Server::spawn(models);
        server.meta = Some(json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": client, "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {},
        }));
        server.request("server/discover", json!({}));
        server
    }

    fn spawn(models: &Models) -> Server {
        Server::spawn_with(models, &[])
    }

    fn spawn_with(models: &Models, more: &[&str]) -> Server {
        Server::spawn_on(models, ["--models".as_ref(), models.0.as_os_str()], more)
    }

    /// On what `project` names, with the home of `models`.
    fn spawn_on(models: &Models, project: [&std::ffi::OsStr; 2], more: &[&str]) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_crabsim-mcp"))
            .args(project)
            .args(more)
            .env("CRABSIM_HOME", models.home())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("the server starts");
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (sender, replies) = channel();
        std::thread::spawn(move || {
            for line in output.lines() {
                let Ok(line) = line else { break };
                let message: Value = serde_json::from_str(&line).unwrap_or_else(|error| panic!("not JSON on stdout: {line}: {error}"));
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Server { child, input, replies, next_id: 1, meta: None }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    /// Sends a request and gives its result, failing on a protocol error.
    fn request(&mut self, method: &str, mut params: Value) -> Value {
        if let Some(meta) = &self.meta {
            params["_meta"] = meta.clone();
        }
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let reply = self.replies.recv_timeout(left).unwrap_or_else(|_| panic!("no reply to {method} within a minute"));
            if reply["id"] == id {
                assert!(reply.get("error").is_none(), "{method} gave a protocol error: {reply}");
                return reply["result"].clone();
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({ "name": tool, "arguments": arguments }))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const SMALL: &str = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

#[test]
fn an_agent_lists_the_tools_validates_runs_and_reads_results_over_stdio() {
    let models = Models::new("agent");
    std::fs::write(models.0.join("small.json"), SMALL).unwrap();
    let mut server = Server::start(&models);

    // Every operation is a tool with its description, schemas and hints.
    let listed = server.request("tools/list", json!({}));
    let tools = listed["tools"].as_array().unwrap();
    let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name).unwrap_or_else(|| panic!("no tool {name}: {listed}")).clone();
    assert_eq!(tools.len(), 87, "{listed}");
    // edit_model was the user's from the change operations (spec issue 353, PR E4) and is gone
    // since its PR E8.
    for users_own in ["take_model", "revoke_claim", "block_agent", "unblock_agent", "keep_macro", "answer_request", "allow_rust", "use_library", "edit_model", "set_stream", "list_unseen", "allow_unseen"] {
        assert!(!tools.iter().any(|tool| tool["name"] == users_own), "{users_own} is the user's own");
    }
    for given_by_a_profile in ["add_expectations", "set_expectation", "remove_expectations", "add_scenario", "set_scenario", "remove_scenario"] {
        assert!(!tools.iter().any(|tool| tool["name"] == given_by_a_profile), "{given_by_a_profile} only where a profile names it");
    }
    for read_only in ["validate_model", "list_models", "read_model", "model_file_format", "get_attributes", "describe_model", "query_model", "get_editors", "compare_runs", "run_status", "run_results", "find_bottleneck", "query_results", "list_figures", "syntax", "wait_for_answer", "get_decisions", "get_code", "get_performance", "experiment_table", "debug_start", "debug_continue", "debug_step", "debug_try", "debug_stop", "draw_model", "read_drawing"] {
        assert_eq!(tool(read_only)["annotations"]["readOnlyHint"], true, "{read_only}");
    }
    for destructive in ["write_model", "remove_instances", "set_instance_values", "write_code", "edit_code", "undo_code", "delete_model", "export_model", "forget_run"] {
        assert_eq!(tool(destructive)["annotations"]["readOnlyHint"], false, "{destructive}");
        assert_eq!(tool(destructive)["annotations"]["destructiveHint"], true, "{destructive}");
    }
    assert_eq!(tool("start_run")["annotations"]["destructiveHint"], false);
    let start_run = tool("start_run");
    assert!(start_run["description"].as_str().unwrap().contains("splitmix64"));
    assert_eq!(start_run["inputSchema"]["type"], "object");
    assert_eq!(start_run["outputSchema"]["properties"]["run"]["type"], "string");

    // Validate, start a short run, poll it and read its results.
    let validated = server.call("validate_model", json!({ "path": "small.json" }));
    assert_eq!(validated["isError"], false, "{validated}");
    assert_eq!(validated["structuredContent"], json!({ "valid": true, "problems": [], "warnings": [], "changed_outside": true }), "written by the test, not by crabsim");

    let started = server.call("start_run", json!({ "model": "small.json", "seed": 3, "length": "2:00:00", "observations": 2 }));
    let run = started["structuredContent"]["run"].as_str().unwrap().to_string();
    assert_eq!(run, "run-1");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let status = server.call("run_status", json!({ "run": run }));
        if status["structuredContent"]["state"] == "done" {
            break;
        }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let results = server.call("run_results", json!({ "run": run }));
    let content = &results["structuredContent"];
    assert_eq!(content["source"], "mcp");
    assert_eq!(content["observations"], 2);
    assert_eq!(content["failed_observations"], json!([]));
    let out = content["objects"].as_array().unwrap().iter().find(|object| object["name"] == "Out").expect("every Drain is shown");
    assert!(out["figures"]["throughput_per_hour"]["mean"].as_f64().unwrap() > 0.0, "{content}");
    // The text content holds the same, for clients that read only text.
    let text: Value = serde_json::from_str(results["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, content);

    // A claim on a file another agent holds is refused, naming it. Claims aren't queued.
    let other = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Mcp)).unwrap();
    other.call("claim_model", json!({ "path": "small.json", "goal": "a tidier model", "doing": "renaming" })).unwrap();
    let in_use = server.call("claim_model", json!({ "path": "small.json", "goal": "check the name", "doing": "claiming" }));
    assert_eq!(in_use["isError"], true, "{in_use}");
    let error: Value = serde_json::from_str(in_use["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(error["kind"], "model_in_use");
    assert!(error["message"].as_str().unwrap().contains("a tidier model"), "{error}");
    drop(other);

    // A claim shows the agent by the name its harness gave when it connected.
    let claimed = server.call("claim_model", json!({ "path": "small.json", "goal": "check the name", "doing": "claiming" }));
    assert_eq!(claimed["structuredContent"]["file"]["claim"]["client"], "crabsim-test", "{claimed}");
    assert_eq!(claimed["structuredContent"]["file"]["claim"]["goal"], "check the name", "{claimed}");

    // A failure comes back as a tool result marked as an error, for the agent to read.
    let failed = server.call("read_model", json!({ "path": "../outside.json" }));
    assert_eq!(failed["isError"], true, "{failed}");
    let error: Value = serde_json::from_str(failed["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(error["kind"], "outside_models_folder");
    let invalid = server.call("validate_model", json!({}));
    assert_eq!(invalid["isError"], true);
    let unknown = server.call("no_such_tool", json!({}));
    assert_eq!(unknown["isError"], true);
}

/// A picture is an image in the answer. It comes with no structured content, beside which Claude
/// Code leaves images out, and so with no output schema, which would have a client ask for some.
#[test]
fn a_drawn_model_is_an_image_in_the_answer() {
    let models = Models::new("image");
    std::fs::write(models.0.join("small.json"), SMALL).unwrap();
    let mut server = Server::start(&models);
    let listed = server.request("tools/list", json!({}));
    let tool = listed["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "draw_model").unwrap().clone();
    assert!(tool.get("outputSchema").is_none(), "{tool}");
    let drawn = server.call("draw_model", json!({ "path": "small.json" }));
    assert!(drawn["isError"] == false && drawn.get("structuredContent").is_none(), "{drawn}");
    let [text, image] = drawn["content"].as_array().unwrap().as_slice() else { panic!("{drawn}") };
    let said: Value = serde_json::from_str(text["text"].as_str().unwrap()).unwrap();
    assert!(said["pixels_per_metre"].is_number() && said.get("image").is_none(), "{said}");
    assert_eq!((&image["type"], &image["mimeType"]), (&json!("image"), &json!("image/png")));
    assert!(image["data"].as_str().unwrap().starts_with("iVBORw0KGgo"), "a PNG in Base64");
    let refused = server.call("draw_model", json!({ "path": "small.json", "around": ["Nothing"] }));
    assert_eq!(refused["isError"], true, "{refused}");
}

#[test]
fn a_client_that_names_itself_in_each_request_is_shown_by_that_name() {
    let models = Models::new("discover");
    std::fs::write(models.0.join("small.json"), SMALL).unwrap();
    let mut server = Server::start_without_initialize(&models, "claude-code");
    let claimed = server.call("claim_model", json!({ "path": "small.json", "goal": "check the name", "doing": "claiming" }));
    assert_eq!(claimed["structuredContent"]["file"]["claim"]["client"], "claude-code", "{claimed}");
}

/// crabsim's chat names the agent with `--agent`, the name it sets in the agent's `CRABSIM_AGENT`,
/// so the CLI in the agent's shell finds this process as the same agent (ADR 0033).
#[test]
fn a_name_given_with_agent_stays_whatever_the_harness_says() {
    let models = Models::new("named");
    std::fs::write(models.0.join("small.json"), SMALL).unwrap();
    let mut server = Server::spawn_with(&models, &["--agent", "copilot-cli"]);
    server.meta = Some(json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "something-else", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    }));
    server.request("server/discover", json!({}));
    let claimed = server.call("claim_model", json!({ "path": "small.json", "goal": "check the name", "doing": "claiming" }));
    assert_eq!(claimed["structuredContent"]["file"]["claim"]["client"], "copilot-cli", "{claimed}");
    let processes = std::fs::canonicalize(&models.0).unwrap().join(".crabsim").join("processes");
    let named: Vec<String> = std::fs::read_dir(processes).unwrap().flatten().filter(|entry| entry.path().extension().is_some_and(|extension| extension == "agent")).map(|entry| std::fs::read_to_string(entry.path()).unwrap()).collect();
    assert_eq!(named, ["copilot-cli"], "the process is noted as the agent its CLI finds");
    assert!(std::fs::canonicalize(&models.0).unwrap().join(".crabsim/drafts/copilot-cli").is_dir(), "its drafts folder is made");
}

#[test]
fn a_wait_the_client_cancels_leaves_the_users_answer_for_its_next_call() {
    let models = Models::new("cancel");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": SMALL.replace(r#""format_version":2"#, r#""format_version":3"#) })).unwrap();
    let mut server = Server::start(&models);
    server.call("claim_model", json!({ "path": "line.json", "goal": "agree what the line does", "doing": "proposing" }));
    let proposed = server.call("add_request", json!({ "path": "line.json", "words": "keep it busy", "drafts": [{ "id": "busy", "text": "Work.working_share since start >= 70%", "scenarios": ["Without breakdowns"] }] }));
    assert!(proposed.get("isError").is_none_or(|error| error == &json!(false)), "{proposed}");
    // The wait, which the client gives up on, as Claude Code does when its user presses Esc.
    let id = server.next_id;
    server.next_id += 1;
    server.send(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "wait_for_answer", "arguments": { "path": "line.json", "wait_s": 30 } } }));
    std::thread::sleep(Duration::from_millis(500));
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id, "reason": "the user pressed Esc" } }));
    std::thread::sleep(Duration::from_millis(700));
    user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    // Long enough for a wait still running to take the answer the client never receives.
    std::thread::sleep(Duration::from_millis(1000));
    let status = server.call("get_status", json!({ "path": "line.json" }));
    assert_eq!(status["structuredContent"]["unseen_answers"][0]["answer"], "accept", "{status}");
}

/// The agreed-lines operations (spec issue 353, PR E4) are offered only to an agent whose profile
/// or `--operations` names them, beside `all` of everyone's, and then add lines the user agrees
/// at once; to another agent they are refused, as are the user's own.
#[test]
fn the_agreed_lines_operations_are_offered_only_where_named() {
    let models = Models::new("agreed-group");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&models.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "small.json", "text": SMALL })).unwrap();
    let names = |server: &mut Server| -> Vec<String> { server.request("tools/list", json!({}))["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect() };
    let mut plain = Server::start(&models);
    let offered = names(&mut plain);
    assert!(!offered.iter().any(|name| name == "add_expectations"));
    plain.call("claim_model", json!({ "path": "small.json", "goal": "agree", "doing": "trying" }));
    let refused = plain.call("add_expectations", json!({ "path": "small.json", "expectations": [{ "text": "Work.working_share since start >= 10%" }] }));
    assert_eq!(refused["isError"], true, "{refused}");
    plain.call("release_model", json!({ "path": "small.json" }));
    drop(plain);

    let mut given = Server::spawn_with(&models, &["--operations", "all,add_expectations,set_expectation,remove_expectations"]);
    given.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }));
    given.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let offered = names(&mut given);
    assert_eq!(offered.len(), 90, "all of everyone's and the three named: {offered:?}");
    assert!(!offered.iter().any(|name| name == "edit_model" || name == "set_stream"), "never the user's own: {offered:?}");
    given.call("claim_model", json!({ "path": "small.json", "goal": "agree", "doing": "writing the lines" }));
    let added = given.call("add_expectations", json!({ "path": "small.json", "expectations": [{ "id": "busy", "text": "Work.working_share since start >= 10%", "scenarios": ["Without breakdowns"] }] }));
    assert!(added.get("isError").is_none_or(|error| error == &json!(false)), "{added}");
    let model: Value = serde_json::from_str(&std::fs::read_to_string(models.0.join("small.json")).unwrap()).unwrap();
    assert_eq!(model["expectations"][0]["id"], "busy", "agreed at once: {model}");
    // Still not the user's answers (open question 4).
    let answered = given.call("answer_request", json!({ "path": "small.json", "request": "r1", "answer": "accept" }));
    assert_eq!(answered["isError"], true, "{answered}");
}

#[test]
fn the_server_refuses_to_start_on_a_folder_holding_source_code() {
    let models = Models::new("source");
    std::fs::write(models.0.join("Cargo.toml"), "[package]").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_crabsim-mcp")).arg("--models").arg(&models.0).stdin(Stdio::null()).output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("source code"), "{output:?}");
    assert!(output.stdout.is_empty(), "nothing on the protocol's channel");
    assert!(!models.0.join(".crabsim").exists());
}

/// An agent on a crabsim file (ADR 0049): what its instructions name is there to read, beside
/// nothing but the file itself, and what it changes is in the file.
#[test]
fn an_agent_works_on_a_crabsim_file() {
    let models = Models::new("file");
    let file = models.0.join("Seat line.crabsim");
    let start = |file: &std::path::Path| Command::new(env!("CARGO_BIN_EXE_crabsim-mcp")).arg("--file").arg(file).env("CRABSIM_HOME", models.home()).stdin(Stdio::null()).output().unwrap();
    let none = start(&file);
    assert!(!none.status.success() && String::from_utf8_lossy(&none.stderr).contains("there is no crabsim file"), "{none:?}");
    crabsim_catalogue::make_file(&file).unwrap();

    let mut server = Server::spawn_on(&models, ["--file".as_ref(), file.as_os_str()], &[]);
    let initialised = server.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }));
    let instructions = initialised["instructions"].as_str().unwrap();
    assert!(instructions.contains("one crabsim file") && instructions.contains("two above your drafts folder"), "{instructions}");
    let drafts = std::path::PathBuf::from(instructions.split_once("Your drafts folder is ").unwrap().1.split_once(": save").unwrap().0);
    let work = drafts.parent().unwrap().parent().unwrap();
    assert!(drafts.is_dir() && work.join("format/index.md").is_file() && work.join("results-tables.md").is_file(), "{instructions}");
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    std::fs::write(drafts.join("small.json"), SMALL).unwrap();
    server.call("claim_model", json!({ "path": "small.json", "goal": "g", "doing": "d" }));
    let written = server.call("write_model", json!({ "path": "small.json", "file": "small.json" }));
    assert_eq!(written["isError"], false, "{written}");
    let run = server.call("start_run", json!({ "model": "small.json", "length": "8h", "quick": true, "wait": 30 }));
    assert_eq!(run["isError"], false, "{run}");
    drop(server);
    let there: Vec<String> = std::fs::read_dir(&models.0).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| !name.contains("Seat line.crabsim")).collect();
    assert_eq!(there, Vec::<String>::new(), "nothing lies beside the file");
    let mut settings = crabsim_catalogue::Settings::new(&file, crabsim_catalogue::Source::Cli);
    settings.home = Some(models.home());
    let user = crabsim_catalogue::Catalogue::open(settings).unwrap();
    assert!(user.folder().tree().has_file("small.json"), "it was killed, and its change is there");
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

/// The texts for agents a crabsim file brings reach an agent only after the user's yes (spec issue
/// 478 F7): until then its instructions say that some wait, and nothing of what they say.
#[test]
fn a_crabsim_files_texts_reach_an_agent_after_the_users_yes() {
    let models = Models::new("unseen");
    let file = models.0.join("Seat line.crabsim");
    crabsim_catalogue::make_file(&file).unwrap();
    put(&file, "agent/agents.md", "Call every Station a machine.");
    let instructions = || {
        let mut server = Server::spawn_on(&models, ["--file".as_ref(), file.as_os_str()], &[]);
        server.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }))["instructions"].as_str().unwrap().to_string()
    };
    let before = instructions();
    assert!(before.contains("tell the user that they wait") && !before.contains("Call every Station"), "{before}");

    let mut settings = crabsim_catalogue::Settings::new(&file, crabsim_catalogue::Source::Cli);
    settings.home = Some(models.home());
    let user = crabsim_catalogue::Catalogue::open(settings).unwrap();
    let waiting = user.call("list_unseen", json!({})).unwrap();
    user.call("allow_unseen", json!({ "texts": [waiting["texts"][0]["hash"]] })).unwrap();
    drop(user);
    let after = instructions();
    assert!(!after.contains("tell the user that they wait"), "{after}");
    let guidance = after.split_once("own guidance for agents is ").unwrap().1.split_once(": read it").unwrap().0;
    assert_eq!(std::fs::read_to_string(guidance).unwrap(), "Call every Station a machine.");
}

/// The tools the owner's two chat trials loaded through Claude Code's `ToolSearch` (issue 58):
/// Claude Code shows an MCP server's tools by name and loads a tool's schema when the model asks.
/// edit_model, which both loaded, is gone (spec issue 353, PR E8), so it counts nothing now.
const CHAT_2_LOADED: [&str; 10] = ["edit_model", "syntax", "start_run", "query_results", "query_model", "get_status", "get_attributes", "find_bottleneck", "delete_model", "claim_model"];
const CHAT_3_LOADED: [&str; 12] =
    ["get_status", "describe_model", "syntax", "list_figures", "edit_model", "find_bottleneck", "run_results", "get_attributes", "claim_model", "release_model", "run_scenarios", "run_status"];

/// What a model sees of a tool: its name, description and input schema, in bytes. Output schemas
/// aren't shown to it: the Messages API has no field for them.
fn shown_size(tool: &Value) -> usize {
    json!({ "name": tool["name"], "description": tool["description"], "inputSchema": tool["inputSchema"] }).to_string().len()
}

/// The tool list as a harness gets it, with `list_libraries` switched on, as #339 measures it.
fn tool_list(name: &str) -> (Value, Vec<(usize, String)>) {
    let models = Models::new(name);
    models.switch_on_listing();
    let mut server = Server::spawn(&models);
    let initialised = server.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }));
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let listed = server.request("tools/list", json!({}));
    let mut each: Vec<(usize, String)> = listed["tools"].as_array().unwrap().iter().map(|tool| (shown_size(tool), tool["name"].as_str().unwrap().to_string())).collect();
    each.sort_by(|a, b| b.cmp(a));
    (json!({ "initialised": initialised, "listed": listed }), each)
}

/// What the tool list costs a model, measured as issue 58 does, printed:
/// `cargo test -p crabsim-mcp --test stdio -- --ignored --nocapture the_tool_lists_size`
#[test]
#[ignore = "a measurement, printed: run it on demand"]
fn the_tool_lists_size() {
    let (both, each) = tool_list("size");
    let tools = both["listed"]["tools"].as_array().unwrap();
    let kb = |bytes: usize| bytes as f64 / 1000.0;
    let size_of = |names: &[&str]| each.iter().filter(|(_, name)| names.contains(&name.as_str())).map(|(bytes, _)| bytes).sum::<usize>();
    println!("{} tools", tools.len());
    println!("whole tools/list response: {:.1} KB", kb(both["listed"].to_string().len()));
    println!("what the model sees of the whole list (name, description, input schema): {:.1} KB", kb(each.iter().map(|(bytes, _)| bytes).sum()));
    println!("  descriptions {:.1} KB, input schemas {:.1} KB", kb(tools.iter().map(|tool| tool["description"].as_str().unwrap().len()).sum()), kb(tools.iter().map(|tool| tool["inputSchema"].to_string().len()).sum()));
    println!("what chat 2 loaded through ToolSearch: {:.1} KB, chat 3: {:.1} KB", kb(size_of(&CHAT_2_LOADED)), kb(size_of(&CHAT_3_LOADED)));
    println!("output schemas, which the model doesn't see: {:.1} KB", kb(tools.iter().map(|tool| tool["outputSchema"].to_string().len()).sum()));
    println!("instructions: {:.1} KB", kb(both["initialised"]["instructions"].as_str().unwrap_or_default().len()));
    for (bytes, name) in &each {
        println!("  {name}: {:.1} KB", kb(*bytes));
    }
}

/// What the whole tool list may cost a model, and what any one tool may. It was 10% over 58,927
/// bytes after issue 58's PR 4 (2026-12-02); spec issue 258's PR 3 lowered it to 3% over the
/// 62.1 KB of 2026-12-09, after specs 251 and 258 added drafts, `full` and `all`, which make
/// answers smaller but the list larger. The stacks merged on 2026-12-09 took it to 72,000, and
/// spec issue 156's debugging tools (PR 3c-1) to 73,700, about 1,700 bytes more, as Marcus agreed, and its line breakpoints
/// (PR 3c-2) to 74,500. Libraries (spec issue 339, PR A1) added `get_library` and add_request's
/// `use_library`, about 1,200 bytes, as #339 says the budget rises by what the new tools measure,
/// and its library drafts (PR A2) `grant` and the code operations' `library`, about 800 more.
/// The edit tools (spec issue 353, PR E2) answering query_model on a model with problems and
/// list_models' `with_problems` added 152 bytes, the budget rising by what they measure, as the
/// spec says for its PRs. Its change operations (PR E4) took the list from 76,636 bytes to
/// 84,974, edit_model's 9,969 leaving it and 24 operations of 18.3 KB coming, against the
/// ADR's 12 to 15 KB: each brings its own `path`, `expected_hash` and name. PR E5's `quick` took it
/// to 85,031, variants' `changes` leaving the schema. Libraries' export and import (spec issue
/// 339, PR A3) took it to 86,220, measured with `list_libraries` switched on as #339 says: 200
/// bytes for that tool, and add_request's `import_library` and use_library's `versions`, about
/// 1,000. Scenarios (spec issue 386, S2) went 1,500 over and were paid for by trimming
/// descriptions, and so were the enums' `set_enums` and `rename_enum` (spec issue 403, T3),
/// about 1,200, layouts' three tools (spec issue 416, L2), about 3,600, and what own attributes
/// and functions (spec issue 403, T7) added to descriptions, under 100, with no operation of
/// their own. The hall in `set_layout` and `draw_model` (spec issue 416, L5) went 2,600 over and
/// were paid for the same way, a third of it by `syntax`, whose kinds had a description each. `read_drawing` (spec issue 416, L10) raised it by 800, what it
/// measures, there being no words left that are said twice. Layout rules (spec issue 416, L8) raised
/// it by 300 without an operation of their own: which lines have no scenarios, their figures, and
/// that they keep a layout from agents. Tables (spec issue 403, T11) raised it by 4,100: 3,950 for
/// their five tools, which name a table, a row and a column the same way and say how only once, in
/// get_rows, and the rest for a cell in the command language. Finding and sorting rows (spec issue
/// 447, F4) raised it by 800, about 570 of them for `sort_rows`; Marcus agreed to about 1,000. Raise them only on purpose, saying why in the handoff.
const WHOLE_LIST_BUDGET: usize = 93_050;
const ONE_TOOL_BUDGET: usize = 10_000;

/// Issue 58: the tool list doesn't grow back unnoticed.
#[test]
fn the_tool_list_stays_within_its_budget() {
    let (_, each) = tool_list("budget");
    let whole: usize = each.iter().map(|(bytes, _)| bytes).sum();
    assert!(whole <= WHOLE_LIST_BUDGET, "the tool list costs a model {whole} bytes, over its budget of {WHOLE_LIST_BUDGET}: {each:?}");
    for (bytes, name) in &each {
        assert!(*bytes <= ONE_TOOL_BUDGET, "{name} costs a model {bytes} bytes, over the {ONE_TOOL_BUDGET} any one tool may");
    }
}

/// `list_libraries` is in an agent's tool list only while the user has switched it on (ADR 0040).
#[test]
fn list_libraries_is_listed_only_while_the_user_switched_it_on() {
    let names = |models: &Models| {
        let mut server = Server::spawn(models);
        server.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "crabsim-test", "version": "1" } }));
        server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let listed = server.request("tools/list", json!({}));
        listed["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let models = Models::new("listing");
    let off = names(&models);
    assert!(!off.contains(&"list_libraries".to_string()) && off.contains(&"get_library".to_string()), "{off:?}");
    models.switch_on_listing();
    assert!(names(&models).contains(&"list_libraries".to_string()));
}

/// An agent profile narrows crabsim's operations and gives its own first message (ADR 0035), and
/// a profile there is none of keeps the server from starting.
#[test]
fn a_profile_gives_its_first_message_and_only_its_operations() {
    let models = Models::new("profile");
    std::fs::write(models.0.join("small.json"), SMALL).unwrap();
    let profiles = models.0.join("agent").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("reader.md"), "---\nname: reader\ntools:\n  - Read\n  - crabsim: [get_status, describe_model]\n---\nYou only read models.\n").unwrap();
    let mut server = Server::spawn_with(&models, &["--profile", "reader"]);
    let initialised = server.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "reader-test", "version": "1" } }));
    let instructions = initialised["instructions"].as_str().unwrap_or_default();
    assert!(instructions.starts_with("You only read models.") && !instructions.contains("add_request"), "{instructions}");
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let tools = server.request("tools/list", json!({}));
    let mut names: Vec<_> = tools["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, ["describe_model", "get_status"]);
    let refused = server.call("claim_model", json!({ "path": "small.json", "goal": "change it", "doing": "claiming" }));
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused["content"][0]["text"].as_str().unwrap().contains("not_allowed"), "{refused}");
    let narrowed = server.call("describe_model", json!({ "path": "small.json" }));
    assert_ne!(narrowed["isError"], true, "{narrowed}");
    drop(server);

    let output = Command::new(env!("CARGO_BIN_EXE_crabsim-mcp")).arg("--models").arg(&models.0).args(["--profile", "nobody"]).stdin(Stdio::null()).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && said.contains("no agent profile `nobody`") && said.contains("crabsim, reader"), "{said}");
    let output = Command::new(env!("CARGO_BIN_EXE_crabsim-mcp")).arg("--models").arg(&models.0).args(["--operations", "get_status,revoke_claim"]).stdin(Stdio::null()).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && said.contains("revoke_claim"), "the user's own operation is never an agent's: {said}");
}
