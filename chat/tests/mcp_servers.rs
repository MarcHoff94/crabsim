//! The MCP servers the user adds for agents in Settings (ADR 0035 as amended, spec issue 417, PR
//! M1): added, tried, switched on, given to a new conversation and called, with a small MCP server
//! made for these tests; and an environment value set for one kept out of the models folder, the
//! results store and the chat's recording.

use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use crabsim_chat::{Chat, Conversation, Entry, FakeAgent, Operations, Phase, Recording, SERVERS_CHANGED, Project, Setup};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const KEY: &str = "k3y-of-the-layout-server";

/// A models folder and crabsim's home beside it, removed when dropped.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let root = std::env::temp_dir().join(format!("crabsim-mcp-servers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        Place(root)
    }

    fn models(&self) -> PathBuf {
        self.0.join("models")
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(self.models(), source);
        settings.home = Some(self.0.join("home"));
        Catalogue::open(settings).unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The input that adds the test server with the arguments and the key given.
fn layout_reader(args: &[&str], key: &str) -> Value {
    json!({ "name": "layout-reader", "command": env!("CARGO_BIN_EXE_crabsim-fake-mcp"), "args": args, "env": [{ "name": "LAYOUT_KEY", "value": key }] })
}

fn names(server: &Value) -> Vec<&str> {
    server["found"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect()
}

fn setup(place: &Place, catalogue: &Catalogue, profile: &str) -> Setup {
    let profile = catalogue.profile(profile).unwrap();
    assert!(profile.problems.is_empty(), "{:?}", profile.problems);
    Setup { project: Project::Folder(place.models()), mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: String::new(), profile: Some(profile) }
}

/// The conversation up to its session, and the `session/new` crabsim sent.
fn opened(setup: Setup) -> (Conversation, Value) {
    let mut conversation = Conversation::new(setup);
    conversation.outgoing();
    let agent = json!({ "name": "@agentclientprotocol/claude-agent-acp", "version": "1" });
    conversation.receive(&json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentCapabilities": {}, "agentInfo": agent } }).to_string());
    let new = conversation.outgoing().pop().unwrap();
    conversation.receive(&json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } }).to_string());
    (conversation, new)
}

fn until(chat: &mut Chat, done: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(chat) {
        assert!(Instant::now() < deadline, "timed out: {:#?}", chat.conversation().entries());
        chat.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every file under `folder` whose bytes hold `words`.
fn holding(folder: &Path, words: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(holding(&path, words));
        } else if std::fs::read(&path).unwrap_or_default().windows(words.len()).any(|bytes| bytes == words.as_bytes()) {
            found.push(path);
        }
    }
    found
}

#[test]
fn trying_a_server_lists_its_tools_and_one_that_fails_says_why() {
    let place = Place::new("trying");
    let user = place.open(Source::Cli);
    user.call("add_mcp_server", layout_reader(&[], KEY)).unwrap();
    let tried = user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap();
    assert_eq!(names(&tried["server"]), ["read_layout", "measure_layout", "write_layout"], "both pages");
    assert_eq!(tried["server"]["found"][0]["description"], "Reads a layout file");
    let listed = user.call("list_mcp_servers", json!({})).unwrap();
    assert_eq!(listed["servers"][0], tried["server"], "what it found is kept");

    // Started another way it may have other tools. This one speaks only the revision of MCP
    // without a handshake.
    let changed = user.call("set_mcp_server", json!({ "name": "layout-reader", "args": ["--later"] })).unwrap();
    assert!(changed["server"].get("found").is_none(), "{changed}");
    let later = user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap();
    assert_eq!(names(&later["server"]).len(), 3);

    let fails = |env: Value| {
        user.call("set_mcp_server", json!({ "name": "layout-reader", "args": [], "env": env })).unwrap();
        let error = user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap_err();
        assert_eq!(error.kind, ErrorKind::RunError);
        error.message
    };
    assert_eq!(fails(json!([])), "layout-reader ended (exit code 3) before it listed its tools. It said:\nLAYOUT_KEY isn't set");
    let refused = fails(json!([{ "name": "LAYOUT_KEY", "value": "wrong-key-of-mine" }]));
    assert!(refused.ends_with("the key * was refused"), "its own words, without the value: {refused}");

    user.call("set_mcp_server", json!({ "name": "layout-reader", "command": "crabsim-no-such-program" })).unwrap();
    let missing = user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap_err().message;
    assert!(missing.contains("there is no program `crabsim-no-such-program` on this PC"), "{missing}");
}

#[test]
fn trying_a_server_that_never_answers_can_be_stopped() {
    let place = Place::new("silent");
    let user = place.open(Source::Cli);
    user.call("add_mcp_server", layout_reader(&["--silent"], KEY)).unwrap();
    let started = Instant::now();
    let stopped = user.call_cancellable("try_mcp_server", json!({ "name": "layout-reader" }), &|| started.elapsed() > Duration::from_millis(300)).unwrap_err();
    assert_eq!(stopped.kind, ErrorKind::Cancelled, "{stopped}");
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// Added, it reaches no agent until it is switched on; then crabsim's own profile gives it, with
/// the tools chosen, and a profile of the user's gives it only by naming it.
#[test]
fn a_new_conversation_gets_the_servers_switched_on_and_an_open_one_says_it_keeps_its_own() {
    let place = Place::new("given");
    let user = place.open(Source::Cli);
    user.call("add_mcp_server", layout_reader(&[], KEY)).unwrap();
    user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap();
    let others = |new: &Value| new["params"]["mcpServers"].as_array().unwrap()[1..].to_vec();
    let (mut conversation, new) = opened(setup(&place, &user, "crabsim"));
    assert_eq!(others(&new), Vec::<Value>::new(), "off, no agent gets it");
    assert!(new["params"].get("_meta").is_none());

    user.call("set_mcp_server", json!({ "name": "layout-reader", "on": true, "tools": ["read_layout"] })).unwrap();
    let now = || user.profile("crabsim").unwrap().mcp_servers;
    let said = |conversation: &Conversation| conversation.entries().iter().filter(|entry| matches!(entry, Entry::Info(text) if text == SERVERS_CHANGED)).count();
    conversation.set_other_servers(now());
    conversation.set_other_servers(now());
    assert_eq!(said(&conversation), 1, "the open conversation says so, once");
    conversation.new_conversation().unwrap();
    let new = conversation.outgoing().pop().unwrap();
    assert_eq!(new["method"], "session/new");
    let given = others(&new);
    assert_eq!((given.len(), &given[0]["name"], &given[0]["env"]), (1, &json!("layout-reader"), &json!([{ "name": "LAYOUT_KEY", "value": KEY }])));
    assert_eq!(new["params"]["_meta"]["claudeCode"]["options"]["disallowedTools"], json!(["mcp__layout-reader__measure_layout", "mcp__layout-reader__write_layout"]));
    conversation.receive(&json!({ "jsonrpc": "2.0", "id": 3, "result": { "sessionId": "s2" } }).to_string());
    conversation.set_other_servers(now());
    assert_eq!(said(&conversation), 0, "it has them as they are");

    // Exactly as the agent is given it, it starts and its tool is called.
    let mut server = Command::new(given[0]["command"].as_str().unwrap()).env("LAYOUT_KEY", given[0]["env"][0]["value"].as_str().unwrap()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read_layout", "arguments": { "file": "hall.dxf" } } })).unwrap();
    let answer = BufReader::new(server.stdout.take().unwrap()).lines().map_while(Result::ok).find(|line| line.starts_with('{')).unwrap();
    assert!(answer.contains("read hall.dxf"), "{answer}");
    drop(stdin);
    server.wait().unwrap();

    // A profile of the user's says exactly which tools its agent has.
    let profiles = place.models().join("agent").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("plain.md"), "---\ndescription: Mine.\n---\nRead models.\n").unwrap();
    std::fs::write(profiles.join("planner.md"), "---\ntools:\n  - Read\n  - crabsim: all\n  - mcp: layout-reader\n---\nPlan.\n").unwrap();
    assert!(user.profile("plain").unwrap().mcp_servers.is_empty());
    let (_, new) = opened(setup(&place, &user, "planner"));
    assert_eq!(others(&new)[0]["name"], "layout-reader");
    user.call("set_mcp_server", json!({ "name": "layout-reader", "on": false })).unwrap();
    assert_eq!(user.profile("planner").unwrap().problems, ["its MCP server layout-reader is switched off in Settings"]);
}

/// The key set for a server is in crabsim's home alone: not in the models folder, its results
/// store and history, nor in the recording of a conversation whose agent even says it.
#[test]
fn an_environment_value_is_in_no_recording_and_nowhere_in_the_models_folder() {
    let place = Place::new("hidden");
    let user = place.open(Source::Cli);
    user.call("add_mcp_server", layout_reader(&[], KEY)).unwrap();
    user.call("try_mcp_server", json!({ "name": "layout-reader" })).unwrap();
    user.call("set_mcp_server", json!({ "name": "layout-reader", "on": true, "tools": ["read_layout"] })).unwrap();

    let recording = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings/mcp-server.acp");
    let text = std::fs::read_to_string(recording).unwrap().replace("LAYOUT-KEY-HERE", KEY);
    let (fake, link) = FakeAgent::start(Recording::parse(&text).unwrap(), Arc::new(|| {}));
    let mut chat = Chat::on(link, setup(&place, &user, "crabsim"));
    let log = place.models().join("chat.acp");
    // `Chat::on` has sent only `initialize`; the session, with the key, is opened under the log.
    chat.record_to(&log).unwrap();
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::Ready);
    chat.send("Read hall.dxf");
    until(&mut chat, |chat| !chat.conversation().open_permissions().is_empty());
    let card = chat.conversation().open_permissions()[0];
    chat.answer(card, 0).unwrap();
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::Ready || matches!(chat.conversation().phase(), Phase::Ended(_)));
    fake.finished(Duration::from_secs(5)).unwrap();
    assert!(chat.conversation().tool("t1").unwrap().content[0].contains(KEY), "the user sees what the agent said");
    let refused = chat.conversation().tool("t2").unwrap().note.clone().unwrap();
    assert_eq!(refused, "crabsim refused write_layout: of the MCP server layout-reader, the agent gets only read_layout");

    let recorded = std::fs::read_to_string(&log).unwrap();
    assert!(recorded.contains(r#""env":[{"name":"LAYOUT_KEY","value":"*"}]"#), "{recorded}");
    assert!(recorded.contains("read hall.dxf with the key *"), "{recorded}");
    Recording::parse(&recorded).unwrap();

    // A run, so there is a results store and a history to look in.
    let demo = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/demo.json")).unwrap();
    user.call("write_model", json!({ "path": "demo.json", "text": demo })).unwrap();
    user.call("start_run", json!({ "model": "demo.json", "length": "1h", "observations": 1 })).unwrap();
    user.wait_for_runs();
    drop(user);
    assert!(place.models().join(".crabsim").join("results.sqlite").is_file());
    assert_eq!(holding(&place.models(), KEY), Vec::<PathBuf>::new());
    assert_eq!(holding(&place.0, KEY), [place.0.join("home").join("mcp-servers.json")], "in crabsim's home alone");
}
