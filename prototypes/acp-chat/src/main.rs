//! PROTOTYPE, throwaway, not crabsim code: hosts Claude Code over the Agent Client Protocol in a
//! window, gives it crabsim-mcp on a models folder, and shows everything the agent streams. It
//! answers whether crabsim can host an agent rather than be one (see README.md).
//!
//! ACP is hand-written here as newline-delimited JSON-RPC over the adapter's stdio, read
//! leniently, so updates of protocol version 1 and 2 both show, and anything unknown shows raw.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use serde_json::{json, Value};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// What the agent is told once, before the user's first message, so it leaves agreeing to the
/// window. Shown and editable in the side panel until it's sent.
const PREAMBLE: &str = "[crabsim] You are running inside crabsim's window, through ACP. The crabsim MCP server is connected on the models folder that is your working directory: change models only through its operations. The user sees requests and expectations in a panel beside this chat, with Accept and Ask for changes. When a request waits for the user, say so in one line and end your turn: don't ask for acceptance in chat. crabsim tells you in a message starting with [crabsim] when the user accepts or asks for changes.";

fn main() -> eframe::Result {
    let paths = Paths::find();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1300.0, 850.0]).with_title("crabsim + Claude over ACP (PROTOTYPE)"),
        ..Default::default()
    };
    eframe::run_native("crabsim-acp-prototype", options, Box::new(move |cc| Ok(Box::new(App::new(cc, paths)))))
}

/// Starts a process without a console window of its own.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// A path without Windows' `\\?\` prefix, which other programs misread.
fn plain(path: &Path) -> PathBuf {
    let text = path.display().to_string();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

struct Paths {
    models: PathBuf,
    crabsim: PathBuf,
    mcp: PathBuf,
    node: PathBuf,
    adapter: Result<PathBuf, String>,
}

impl Paths {
    fn find() -> Paths {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo = plain(&here.join("../..").canonicalize().expect("the repository"));
        let models = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| repo.join("../crabsim-162"));
        let models = plain(&models.canonicalize().unwrap_or(models));
        let node = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).map(|dir| dir.join("node.exe")).find(|exe| exe.exists()))
            .flatten()
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\nodejs\node.exe"));
        let package = here.join("node_modules/@agentclientprotocol/claude-agent-acp");
        let adapter = std::fs::read_to_string(package.join("package.json"))
            .map_err(|_| format!("no adapter in {}: run npm install there", here.display()))
            .and_then(|text| {
                let manifest: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
                let bin = match &manifest["bin"] {
                    Value::String(bin) => Some(bin.clone()),
                    Value::Object(bins) => bins.values().next().and_then(Value::as_str).map(String::from),
                    _ => manifest["main"].as_str().map(String::from),
                };
                bin.map(|bin| plain(&package.join(bin))).ok_or_else(|| "the adapter's package.json names no bin".to_string())
            });
        Paths { crabsim: repo.join(r"target\release\crabsim.exe"), mcp: repo.join(r"target\release\crabsim-mcp.exe"), models, node, adapter }
    }
}

enum Incoming {
    Line(String),
    Stderr(String),
    Exited,
    Status(Result<Value, String>),
    Accepted { id: String, said: String },
}

#[derive(Debug, Clone, Copy)]
enum Pending {
    Initialize,
    Authenticate,
    NewSession,
    Prompt,
    SetMode,
}

struct Agent {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
}

enum Entry {
    User(String),
    Crabsim(String),
    Agent { id: Option<String>, text: String },
    Thought { id: Option<String>, text: String },
    Tool { title: String, kind: String, status: String, content: Vec<String>, locations: Vec<String>, input: String, output: String, note: String },
    Plan(Vec<(String, String, String)>),
    Permission { rpc: Value, title: String, input: String, options: Vec<(String, String, String)>, chosen: Option<String> },
    /// A request waiting for the user, drawn from the latest `get_status` as it was when placed:
    /// `signature` tells whether the agent changed it since, and a changed one gets a new card.
    Request { id: String, signature: String },
    Info(String),
}

struct App {
    paths: Paths,
    tx: Sender<Incoming>,
    rx: Receiver<Incoming>,
    ctx: egui::Context,
    agent: Option<Agent>,
    session: Option<String>,
    busy: bool,
    entries: Vec<Entry>,
    tools: HashMap<String, usize>,
    raw: Vec<String>,
    show_raw: bool,
    input: String,
    preamble: String,
    preamble_sent: bool,
    queued: Vec<String>,
    agent_info: String,
    auth_methods: Vec<(String, String, String)>,
    modes: Vec<(String, String)>,
    current_mode: Option<String>,
    commands: Vec<(String, String)>,
    watched: Arc<Mutex<String>>,
    watched_edit: String,
    status: Option<Result<Value, String>>,
    accepted: Option<HashMap<String, bool>>,
    asking: HashMap<String, String>,
    notice: Option<String>,
    /// crabsim's read-only operations, from `crabsim operations --json`: allowed without asking.
    read_only: HashSet<String>,
    /// Each request's signature when its latest card was placed.
    carded: HashMap<String, String>,
    /// What the last Accept or Ask for changes on a request's card came to.
    card_said: HashMap<String, String>,
}

impl App {
    fn new(cc: &eframe::CreationContext, paths: Paths) -> App {
        let (tx, rx) = channel();
        let watched = Arc::new(Mutex::new("line.json".to_string()));
        let mut app = App {
            paths,
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            agent: None,
            session: None,
            busy: false,
            entries: Vec::new(),
            tools: HashMap::new(),
            raw: Vec::new(),
            show_raw: false,
            input: String::new(),
            preamble: PREAMBLE.to_string(),
            preamble_sent: false,
            queued: Vec::new(),
            agent_info: String::new(),
            auth_methods: Vec::new(),
            modes: Vec::new(),
            current_mode: None,
            commands: Vec::new(),
            watched: watched.clone(),
            watched_edit: "line.json".to_string(),
            status: None,
            accepted: None,
            asking: HashMap::new(),
            notice: None,
            read_only: HashSet::new(),
            carded: HashMap::new(),
            card_said: HashMap::new(),
        };
        app.read_only = read_only_operations(&app.paths.crabsim);
        app.watch_status();
        app.start_agent();
        app
    }

    /// Reads the watched model's `get_status` every two seconds, as the user, read-only.
    fn watch_status(&self) {
        let (tx, ctx, watched) = (self.tx.clone(), self.ctx.clone(), self.watched.clone());
        let (crabsim, models) = (self.paths.crabsim.clone(), self.paths.models.clone());
        std::thread::spawn(move || loop {
            let path = watched.lock().unwrap().clone();
            let input = json!({ "path": path }).to_string();
            let output = quiet(Command::new(&crabsim).arg("call").arg("--models").arg(&models).arg("get_status").arg(&input)).output();
            let status = match output {
                Ok(output) => serde_json::from_slice::<Value>(&output.stdout).map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr))),
                Err(error) => Err(format!("can't run {}: {error}", crabsim.display())),
            };
            if tx.send(Incoming::Status(status)).is_err() {
                return;
            }
            ctx.request_repaint();
            std::thread::sleep(Duration::from_secs(2));
        });
    }

    fn start_agent(&mut self) {
        let adapter = match &self.paths.adapter {
            Ok(adapter) => adapter.clone(),
            Err(error) => {
                self.notice = Some(error.clone());
                return;
            }
        };
        let spawned = quiet(Command::new(&self.paths.node).arg(&adapter).current_dir(&self.paths.models).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())).spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                self.notice = Some(format!("can't start {} {}: {error}", self.paths.node.display(), adapter.display()));
                return;
            }
        };
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let stdin = Arc::new(Mutex::new(child.stdin.take().expect("piped")));
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(Incoming::Line(line)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            let _ = tx.send(Incoming::Exited);
            ctx.request_repaint();
        });
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx.send(Incoming::Stderr(line));
                ctx.request_repaint();
            }
        });
        self.agent = Some(Agent { child, stdin, next_id: 1, pending: HashMap::new() });
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "crabsim-acp-prototype", "title": "crabsim (prototype)", "version": "0.0.0" }
            }),
            Pending::Initialize,
        );
    }

    /// Keeps a line for the Raw view and appends it to `acp-session.log`, read after a trial.
    fn record(&mut self, line: String) {
        if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(concat!(env!("CARGO_MANIFEST_DIR"), "/acp-session.log")) {
            let _ = writeln!(log, "{line}");
        }
        self.raw.push(line);
    }

    fn write(&mut self, message: Value) {
        let line = message.to_string();
        self.record(format!("-> {line}"));
        if let Some(agent) = &self.agent {
            let mut stdin = agent.stdin.lock().unwrap();
            let _ = writeln!(stdin, "{line}");
            let _ = stdin.flush();
        }
    }

    fn request(&mut self, method: &str, params: Value, pending: Pending) {
        let Some(agent) = self.agent.as_mut() else { return };
        let id = agent.next_id;
        agent.next_id += 1;
        agent.pending.insert(id, pending);
        self.write(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    fn new_session(&mut self) {
        let models = self.paths.models.display().to_string();
        let server = json!({ "name": "crabsim", "command": self.paths.mcp.display().to_string(), "args": ["--models", models], "env": [] });
        self.request("session/new", json!({ "cwd": models, "mcpServers": [server] }), Pending::NewSession);
    }

    /// Sends a turn: the user's words, or crabsim's note of what the user did in the window.
    fn prompt(&mut self, text: String, shown: Entry) {
        let Some(session) = self.session.clone() else {
            self.notice = Some("no session yet".to_string());
            return;
        };
        let mut sent = text;
        if !self.preamble_sent && !self.preamble.trim().is_empty() {
            sent = format!("{}\n\n{sent}", self.preamble);
            self.entries.push(Entry::Info("crabsim's preamble went with this message (side panel)".to_string()));
        }
        self.preamble_sent = true;
        self.entries.push(shown);
        self.busy = true;
        self.request("session/prompt", json!({ "sessionId": session, "prompt": [{ "type": "text", "text": sent }] }), Pending::Prompt);
    }

    /// Tells the agent what the user did in the window, now if it's idle, else once its turn ends.
    fn tell(&mut self, note: String) {
        if self.busy || self.session.is_none() {
            self.entries.push(Entry::Info(format!("queued for the agent's next turn: {note}")));
            self.queued.push(note);
        } else {
            self.prompt(note.clone(), Entry::Crabsim(note));
        }
    }

    fn after_turn(&mut self) {
        if !self.queued.is_empty() && !self.busy {
            let note = std::mem::take(&mut self.queued).join("\n");
            self.prompt(note.clone(), Entry::Crabsim(note));
        }
    }

    fn cancel(&mut self) {
        let Some(session) = self.session.clone() else { return };
        self.write(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } }));
        let open: Vec<Value> = self.entries.iter_mut().filter_map(|entry| match entry {
            Entry::Permission { rpc, chosen, .. } if chosen.is_none() => {
                *chosen = Some("cancelled".to_string());
                Some(rpc.clone())
            }
            _ => None,
        }).collect();
        for rpc in open {
            self.write(json!({ "jsonrpc": "2.0", "id": rpc, "result": { "outcome": { "outcome": "cancelled" } } }));
        }
    }

    fn handle(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Line(line) => self.line(&line),
            Incoming::Stderr(line) => self.record(format!("stderr: {line}")),
            Incoming::Exited => {
                if let Some(mut agent) = self.agent.take() {
                    let code = agent.child.wait().map(|status| status.to_string()).unwrap_or_default();
                    self.entries.push(Entry::Info(format!("the adapter ended ({code}): see Raw for its stderr")));
                }
                self.busy = false;
            }
            Incoming::Status(status) => self.status_read(status),
            Incoming::Accepted { id, said } => {
                self.card_said.insert(id, said);
            }
        }
    }

    fn line(&mut self, line: &str) {
        self.record(format!("<- {line}"));
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            self.entries.push(Entry::Info(format!("not JSON-RPC: {line}")));
            return;
        };
        match (message["method"].as_str(), message.get("id")) {
            (Some(method), Some(_)) => self.agent_asks(method, &message),
            (Some("session/update"), None) => self.update(&message["params"]["update"]),
            (Some(method), None) => self.entries.push(Entry::Info(format!("notification {method}: {}", message["params"]))),
            (None, Some(id)) => self.response(id.as_u64().unwrap_or(0), &message),
            (None, None) => {}
        }
    }

    fn response(&mut self, id: u64, message: &Value) {
        let pending = self.agent.as_mut().and_then(|agent| agent.pending.remove(&id));
        if let Some(error) = message.get("error") {
            self.entries.push(Entry::Info(format!("{pending:?} refused: {error}")));
            match pending {
                Some(Pending::Prompt) => {
                    self.busy = false;
                    self.after_turn();
                }
                Some(Pending::NewSession) => self.notice = Some("session/new refused: if it needs a login, see Login in the side panel".to_string()),
                _ => {}
            }
            return;
        }
        let result = &message["result"];
        match pending {
            Some(Pending::Initialize) => {
                let info = &result["agentInfo"];
                self.agent_info = format!("{} {} (protocol {})", info["title"].as_str().or(info["name"].as_str()).unwrap_or("agent"), info["version"].as_str().unwrap_or(""), result["protocolVersion"]);
                self.auth_methods = result["authMethods"].as_array().into_iter().flatten().map(|method| (method["id"].as_str().unwrap_or("").to_string(), method["name"].as_str().unwrap_or("").to_string(), method["description"].as_str().unwrap_or("").to_string())).collect();
                self.entries.push(Entry::Info(format!("initialized: {}; capabilities {}", self.agent_info, result["agentCapabilities"])));
                self.new_session();
            }
            Some(Pending::Authenticate) => self.new_session(),
            Some(Pending::NewSession) => {
                self.session = result["sessionId"].as_str().map(String::from);
                self.modes = result["modes"]["availableModes"].as_array().into_iter().flatten().map(|mode| (mode["id"].as_str().unwrap_or("").to_string(), mode["name"].as_str().unwrap_or("").to_string())).collect();
                self.current_mode = result["modes"]["currentModeId"].as_str().map(String::from);
                let mut said = format!("session {} with crabsim-mcp on {}", self.session.as_deref().unwrap_or("?"), self.paths.models.display());
                for key in ["models", "configOptions"] {
                    if !result[key].is_null() {
                        said += &format!("; {key}: {}", result[key]);
                    }
                }
                self.entries.push(Entry::Info(said));
            }
            Some(Pending::Prompt) => {
                self.busy = false;
                self.entries.push(Entry::Info(format!("turn ended: {}", result["stopReason"].as_str().unwrap_or("?"))));
                self.place_cards();
                self.after_turn();
            }
            Some(Pending::SetMode) | None => {}
        }
    }

    /// A request from the agent: a permission to ask the user, or one this client doesn't offer.
    fn agent_asks(&mut self, method: &str, message: &Value) {
        if method != "session/request_permission" {
            self.entries.push(Entry::Info(format!("the agent asked for {method}, which this client doesn't offer")));
            self.write(json!({ "jsonrpc": "2.0", "id": message["id"], "error": { "code": -32601, "message": format!("{method} isn't offered") } }));
            return;
        }
        let params = &message["params"];
        let call = &params["toolCall"];
        let at = call["toolCallId"].as_str().map(|id| {
            self.tool(call);
            self.tool_at(id)
        });
        let title = call["title"].as_str().map(String::from).unwrap_or_else(|| call.to_string());
        let options: Vec<(String, String, String)> = params["options"].as_array().into_iter().flatten().map(|option| (option["optionId"].as_str().unwrap_or("").to_string(), option["name"].as_str().unwrap_or("").to_string(), option["kind"].as_str().unwrap_or("").to_string())).collect();
        // crabsim knows which of its operations only read: those run without asking, once each,
        // so no "don't ask again" rule lands in the models folder, and still show as tool calls.
        let operation = crabsim_operation(call);
        if let Some(operation) = operation.as_ref().filter(|operation| self.read_only.contains(*operation)) {
            let allow = options.iter().find(|(_, _, kind)| kind == "allow_once").or_else(|| options.iter().find(|(_, _, kind)| kind.starts_with("allow")));
            if let Some((option, ..)) = allow {
                let option = option.clone();
                self.write(json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "outcome": { "outcome": "selected", "optionId": option } } }));
                if let Some(Entry::Tool { note, .. }) = at.and_then(|at| self.entries.get_mut(at)) {
                    *note = format!("{operation} only reads: allowed without asking");
                }
                return;
            }
        }
        let input = describe_input(operation.as_deref(), &call["rawInput"]);
        self.entries.push(Entry::Permission { rpc: message["id"].clone(), title, input, options, chosen: None });
    }

    /// Places a card in the chat for each request waiting for the user that has none yet, or
    /// was changed since its card: only between the agent's turns, so it sits under its message.
    fn place_cards(&mut self) {
        if self.busy {
            return;
        }
        let Some(Ok(status)) = &self.status else { return };
        let due: Vec<(String, String)> = status["requests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|request| request["accepted"] != true)
            .map(|request| (request["id"].as_str().unwrap_or("").to_string(), signature(status, request)))
            .filter(|(id, signature)| self.carded.get(id) != Some(signature))
            .collect();
        for (id, signature) in due {
            self.carded.insert(id.clone(), signature.clone());
            self.card_said.remove(&id);
            self.entries.push(Entry::Request { id, signature });
        }
    }

    fn update(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str().unwrap_or("") {
            "agent_message_chunk" => self.chunk(false, update),
            "agent_thought_chunk" => self.chunk(true, update),
            "user_message_chunk" => {}
            "tool_call" | "tool_call_update" => self.tool(update),
            "tool_call_content_chunk" => {
                let id = update["toolCallId"].as_str().unwrap_or("?").to_string();
                let item = tool_content(update.get("content").unwrap_or(update));
                let at = self.tool_at(&id);
                if let Entry::Tool { content, .. } = &mut self.entries[at] {
                    content.push(item);
                }
            }
            "plan" => {
                let entries = update["entries"].as_array().into_iter().flatten().map(|entry| (entry["content"].as_str().unwrap_or("").to_string(), entry["status"].as_str().unwrap_or("").to_string(), entry["priority"].as_str().unwrap_or("").to_string())).collect();
                let since_user = self.entries.iter().rposition(|entry| matches!(entry, Entry::User(_) | Entry::Crabsim(_))).map_or(0, |at| at + 1);
                match self.entries[since_user..].iter().position(|entry| matches!(entry, Entry::Plan(_))) {
                    Some(at) => self.entries[since_user + at] = Entry::Plan(entries),
                    None => self.entries.push(Entry::Plan(entries)),
                }
            }
            "available_commands_update" => {
                self.commands = update["availableCommands"].as_array().into_iter().flatten().map(|command| (command["name"].as_str().unwrap_or("").to_string(), command["description"].as_str().unwrap_or("").to_string())).collect();
            }
            "current_mode_update" => self.current_mode = update["currentModeId"].as_str().map(String::from),
            other => self.entries.push(Entry::Info(format!("update {other}: {update}"))),
        }
    }

    fn chunk(&mut self, thought: bool, update: &Value) {
        let text = block_text(&update["content"]);
        let id = update["messageId"].as_str().map(String::from);
        match self.entries.last_mut() {
            Some(Entry::Thought { id: last, text: so_far }) if thought && *last == id => so_far.push_str(&text),
            Some(Entry::Agent { id: last, text: so_far }) if !thought && *last == id => so_far.push_str(&text),
            _ if thought => self.entries.push(Entry::Thought { id, text }),
            _ => self.entries.push(Entry::Agent { id, text }),
        }
    }

    fn tool_at(&mut self, id: &str) -> usize {
        if let Some(&at) = self.tools.get(id) {
            return at;
        }
        self.entries.push(Entry::Tool { title: String::new(), kind: String::new(), status: "pending".to_string(), content: Vec::new(), locations: Vec::new(), input: String::new(), output: String::new(), note: String::new() });
        self.tools.insert(id.to_string(), self.entries.len() - 1);
        self.entries.len() - 1
    }

    fn tool(&mut self, update: &Value) {
        let id = update["toolCallId"].as_str().unwrap_or("?").to_string();
        let at = self.tool_at(&id);
        let Entry::Tool { title, kind, status, content, locations, input, output, .. } = &mut self.entries[at] else { return };
        if let Some(text) = update["title"].as_str() {
            *title = text.to_string();
        }
        if let Some(text) = update["kind"].as_str() {
            *kind = text.to_string();
        }
        if let Some(text) = update["status"].as_str() {
            *status = text.to_string();
        }
        if let Some(items) = update["content"].as_array() {
            *content = items.iter().map(tool_content).collect();
        }
        if let Some(items) = update["locations"].as_array() {
            *locations = items.iter().map(|place| format!("{}{}", place["path"].as_str().unwrap_or(""), place["line"].as_u64().map(|line| format!(":{line}")).unwrap_or_default())).collect();
        }
        if !update["rawInput"].is_null() {
            *input = serde_json::to_string_pretty(&update["rawInput"]).unwrap_or_default();
        }
        if !update["rawOutput"].is_null() {
            *output = serde_json::to_string_pretty(&update["rawOutput"]).unwrap_or_default();
        }
    }

    /// Notices requests and expectations the user accepted since the last reading, and tells the
    /// agent, so nobody confirms in chat what was clicked in the window.
    fn status_read(&mut self, status: Result<Value, String>) {
        if let Ok(value) = &status {
            if value.get("kind").is_none() {
                let mut now = HashMap::new();
                for request in value["requests"].as_array().into_iter().flatten() {
                    now.insert(format!("request {}", request["id"].as_str().unwrap_or("")), request["accepted"] == true);
                }
                for expectation in value["expectations"].as_array().into_iter().flatten() {
                    now.insert(format!("expectation {}", expectation["id"].as_str().unwrap_or("")), expectation["state"] == "accepted");
                }
                if let Some(before) = &self.accepted {
                    let mut newly: Vec<String> = now.iter().filter(|(id, accepted)| **accepted && before.get(*id) == Some(&false)).map(|(id, _)| id.clone()).collect();
                    newly.sort();
                    if !newly.is_empty() {
                        let path = self.watched.lock().unwrap().clone();
                        self.tell(format!("[crabsim] The user accepted, in crabsim's window, in {path}: {}. Read get_status and carry on.", newly.join(", ")));
                    }
                }
                self.accepted = Some(now);
            }
        }
        self.status = Some(status);
        self.place_cards();
    }

    fn accept(&mut self, id: &str) {
        let (crabsim, models, path, id) = (self.paths.crabsim.clone(), self.paths.models.clone(), self.watched.lock().unwrap().clone(), id.to_string());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.card_said.insert(id.clone(), "accepting…".to_string());
        std::thread::spawn(move || {
            let said = match quiet(Command::new(&crabsim).arg("accept").arg("--models").arg(&models).arg(&path).arg(&id)).output() {
                Ok(output) if output.status.success() => format!("accepted: {}", String::from_utf8_lossy(&output.stdout).trim()),
                Ok(output) => {
                    let said = format!("{}{}", String::from_utf8_lossy(&output.stdout).trim(), String::from_utf8_lossy(&output.stderr).trim());
                    if said.contains("folder_in_use") {
                        format!("refused: crabsim's own window holds this models folder, and only one window may act as you on it. Close it to accept here. ({})", short(&said, 200))
                    } else {
                        format!("refused: {said}")
                    }
                }
                Err(error) => format!("can't run crabsim: {error}"),
            };
            let _ = tx.send(Incoming::Accepted { id, said });
            ctx.request_repaint();
        });
    }
}

/// The names of crabsim's operations that only read.
fn read_only_operations(crabsim: &Path) -> HashSet<String> {
    let Ok(output) = quiet(Command::new(crabsim).arg("operations").arg("--json")).output() else { return HashSet::new() };
    let operations: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    operations.as_array().into_iter().flatten().filter(|operation| operation["effect"] == "read_only").filter_map(|operation| operation["name"].as_str().map(String::from)).collect()
}

/// The crabsim operation a tool call runs, from its MCP tool name or its title.
fn crabsim_operation(call: &Value) -> Option<String> {
    call["name"].as_str().and_then(|name| name.strip_prefix("mcp__crabsim__")).or_else(|| call["title"].as_str().and_then(|title| title.strip_prefix("crabsim: "))).map(String::from)
}

/// What a permission asks to do: an `edit_model` batch as one line per change, else its input.
fn describe_input(operation: Option<&str>, input: &Value) -> String {
    if input.is_null() {
        return String::new();
    }
    if let (Some("edit_model"), Some(changes)) = (operation, input["changes"].as_array()) {
        let mut said = format!("in {}:\n", input["path"].as_str().unwrap_or("?"));
        for change in changes {
            let rest: Vec<String> = change.as_object().into_iter().flatten().filter(|(key, _)| *key != "change").map(|(key, value)| format!("{key}: {}", value.as_str().map(String::from).unwrap_or_else(|| value.to_string()))).collect();
            said += &format!("- {} {}\n", change["change"].as_str().unwrap_or("?"), short(&rest.join(", "), 300));
        }
        return said;
    }
    short(&serde_json::to_string_pretty(input).unwrap_or_default(), 1500)
}

/// What a request card shows: its words, restatement and each expectation's line.
fn signature(status: &Value, request: &Value) -> String {
    let lines: Vec<String> = request["expectations"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|id| expectation(status, id).and_then(|line| line["text"].as_str()).unwrap_or(id).to_string()).collect();
    format!("{}\n{}\n{}", request["words"], request["restatement"], lines.join("\n"))
}

fn expectation<'a>(status: &'a Value, id: &str) -> Option<&'a Value> {
    status["expectations"].as_array()?.iter().find(|line| line["id"] == id)
}

fn request<'a>(status: &'a Value, id: &str) -> Option<&'a Value> {
    status["requests"].as_array()?.iter().find(|request| request["id"] == id)
}

fn block_text(block: &Value) -> String {
    match block["type"].as_str() {
        Some("text") => block["text"].as_str().unwrap_or("").to_string(),
        Some(other) => format!("[{other}]"),
        None => block.to_string(),
    }
}

fn tool_content(item: &Value) -> String {
    match item["type"].as_str() {
        Some("content") => block_text(&item["content"]),
        Some("diff") => {
            let old = item["oldText"].as_str().unwrap_or("");
            let new = item["newText"].as_str().unwrap_or("");
            let mut shown = format!("diff of {}\n", item["path"].as_str().unwrap_or("?"));
            let old_lines: Vec<&str> = old.lines().collect();
            for line in new.lines().filter(|line| !old_lines.contains(line)).take(40) {
                shown += &format!("+ {line}\n");
            }
            let new_lines: Vec<&str> = new.lines().collect();
            for line in old_lines.iter().filter(|line| !new_lines.contains(line)).take(40) {
                shown += &format!("- {line}\n");
            }
            shown
        }
        Some("terminal") => format!("[terminal {}]", item["terminalId"]),
        _ => item.to_string(),
    }
}

fn short(text: &str, most: usize) -> String {
    if text.chars().count() <= most { text.to_string() } else { format!("{}…", text.chars().take(most).collect::<String>()) }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Ok(incoming) = self.rx.try_recv() {
            self.handle(incoming);
        }
        let mut to_send: Option<String> = None;
        let mut answers: Vec<(Value, String)> = Vec::new();
        let mut accept: Option<String> = None;
        let mut ask: Option<(String, String)> = None;
        let mut mode: Option<String> = None;
        let mut login: Option<String> = None;
        let mut cancel = false;
        let mut retry = false;

        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal_wrapped(|row| {
                row.label(egui::RichText::new("PROTOTYPE").strong().color(egui::Color32::from_rgb(240, 160, 60)));
                row.label(if self.agent_info.is_empty() { "starting the adapter…" } else { &self.agent_info });
                row.separator();
                row.label(format!("session: {}", self.session.as_deref().map(|id| short(id, 12)).unwrap_or_else(|| "none".into())));
                if !self.modes.is_empty() {
                    row.separator();
                    egui::ComboBox::from_label("mode").selected_text(self.current_mode.clone().unwrap_or_default()).show_ui(row, |menu| {
                        for (id, name) in &self.modes {
                            if menu.selectable_label(self.current_mode.as_deref() == Some(id), name).clicked() {
                                mode = Some(id.clone());
                            }
                        }
                    });
                }
                row.separator();
                if self.busy {
                    row.spinner();
                    if row.button("Cancel").clicked() {
                        cancel = true;
                    }
                }
                if self.session.is_none() && self.agent.is_some() && !self.agent_info.is_empty() && row.button("Start session").on_hover_text("Asks the agent for a session again, such as after logging in").clicked() {
                    retry = true;
                }
                row.toggle_value(&mut self.show_raw, "Raw");
            });
            if let Some(notice) = &self.notice {
                ui.colored_label(egui::Color32::from_rgb(240, 200, 80), notice);
            }
        });

        egui::Panel::right("crabsim").resizable(true).default_size(420.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("crabsim");
                ui.horizontal(|row| {
                    row.label("Model:");
                    if row.text_edit_singleline(&mut self.watched_edit).lost_focus() {
                        *self.watched.lock().unwrap() = self.watched_edit.clone();
                        self.accepted = None;
                    }
                });
                match &self.status {
                    None => {
                        ui.label("reading get_status…");
                    }
                    Some(Err(error)) => {
                        ui.label(error);
                    }
                    Some(Ok(status)) if status.get("kind").is_some() => {
                        ui.label(status["message"].as_str().unwrap_or(""));
                    }
                    Some(Ok(status)) => {
                        ui.label(egui::RichText::new(format!("Stage: {}", status["stage"].as_str().unwrap_or("?"))).strong().size(16.0));
                        ui.label(format!("Next: {}", status["next"].as_str().unwrap_or("")));
                        let expectations: HashMap<&str, &Value> = status["expectations"].as_array().into_iter().flatten().map(|e| (e["id"].as_str().unwrap_or(""), e)).collect();
                        for request in status["requests"].as_array().into_iter().flatten() {
                            let id = request["id"].as_str().unwrap_or("").to_string();
                            ui.separator();
                            ui.label(egui::RichText::new(format!("{id}: \"{}\"", request["words"].as_str().unwrap_or(""))).strong());
                            ui.label(request["restatement"].as_str().unwrap_or(""));
                            ui.label(format!("{}, {}", request["state"].as_str().unwrap_or(""), if request["accepted"] == true { "accepted" } else { "not accepted yet" }));
                            for expectation in request["expectations"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                                if let Some(line) = expectations.get(expectation) {
                                    ui.label(format!("  {expectation}: {}  [{}, {}]", line["text"].as_str().unwrap_or(""), line["state"].as_str().unwrap_or(""), line["verdict"].as_str().unwrap_or("unchecked")));
                                }
                            }
                            if request["accepted"] != true {
                                ui.horizontal(|row| {
                                    if row.button("Accept").clicked() {
                                        accept = Some(id.clone());
                                    }
                                });
                                let text = self.asking.entry(id.clone()).or_default();
                                ui.horizontal(|row| {
                                    row.add(egui::TextEdit::singleline(text).hint_text("what should change"));
                                    if row.button("Ask for changes").clicked() && !text.trim().is_empty() {
                                        ask = Some((id.clone(), std::mem::take(text)));
                                    }
                                });
                            }
                        }
                        let listed: Vec<&str> = status["requests"].as_array().into_iter().flatten().flat_map(|r| r["expectations"].as_array().into_iter().flatten().filter_map(Value::as_str)).collect();
                        let others: Vec<&&Value> = expectations.iter().filter(|(id, _)| !listed.contains(id)).map(|(_, e)| e).collect();
                        if !others.is_empty() {
                            ui.separator();
                            ui.label(egui::RichText::new("Other expectations").strong());
                            for line in others {
                                ui.label(format!("{}: {}  [{}, {}]", line["id"].as_str().unwrap_or(""), line["text"].as_str().unwrap_or(""), line["state"].as_str().unwrap_or(""), line["verdict"].as_str().unwrap_or("unchecked")));
                            }
                        }
                    }
                }
                ui.add_space(12.0);
                ui.collapsing("Preamble, sent with the first message", |ui| {
                    ui.add_enabled(!self.preamble_sent, egui::TextEdit::multiline(&mut self.preamble).desired_width(f32::INFINITY));
                });
                if !self.auth_methods.is_empty() {
                    ui.collapsing("Login methods the agent offers", |ui| {
                        for (id, name, description) in &self.auth_methods {
                            if ui.button(name).on_hover_text(description).clicked() {
                                login = Some(id.clone());
                            }
                            ui.label(egui::RichText::new(description).small());
                        }
                    });
                }
                ui.collapsing(format!("The agent's commands ({})", self.commands.len()), |ui| {
                    for (name, description) in &self.commands {
                        ui.label(format!("/{name}: {description}"));
                    }
                });
                ui.label(egui::RichText::new(format!("models {}\nmcp {}\nnode {}", self.paths.models.display(), self.paths.mcp.display(), self.paths.node.display())).small());
            });
        });

        egui::Panel::bottom("input").show(ui, |ui| {
            ui.horizontal(|row| {
                let edit = row.add(egui::TextEdit::multiline(&mut self.input).desired_rows(3).desired_width(row.available_width() - 80.0).hint_text("Message the agent (Enter sends, Shift+Enter for a new line)"));
                let enter = edit.has_focus() && row.input(|input| input.key_pressed(egui::Key::Enter) && !input.modifiers.shift);
                let ready = self.session.is_some() && !self.busy;
                if (row.add_enabled(ready, egui::Button::new("Send")).clicked() || (enter && ready)) && !self.input.trim().is_empty() {
                    to_send = Some(std::mem::take(&mut self.input).trim().to_string());
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if self.show_raw {
                    for line in &self.raw {
                        ui.label(egui::RichText::new(short(line, 4000)).monospace().small());
                    }
                    return;
                }
                for (at, entry) in self.entries.iter().enumerate() {
                    match entry {
                        Entry::User(text) => {
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("You").strong());
                            ui.label(text);
                        }
                        Entry::Crabsim(text) => {
                            ui.add_space(8.0);
                            egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(30, 60, 45)).show(ui, |ui| {
                                ui.label(egui::RichText::new("crabsim -> agent").strong());
                                ui.label(text);
                            });
                        }
                        Entry::Agent { text, .. } => {
                            ui.add_space(4.0);
                            ui.label(text);
                        }
                        Entry::Thought { text, .. } => {
                            egui::CollapsingHeader::new(egui::RichText::new(format!("Thinking ({} chars)", text.chars().count())).italics()).id_salt(at).default_open(true).show(ui, |ui| {
                                ui.label(egui::RichText::new(text).italics().color(egui::Color32::GRAY));
                            });
                        }
                        Entry::Tool { title, kind, status, content, locations, input, output, note } => {
                            let head = format!("[{}] {}  ({status})", if kind.is_empty() { "tool" } else { kind }, if title.is_empty() { "…" } else { title });
                            let header = egui::CollapsingHeader::new(egui::RichText::new(head).monospace()).id_salt(at).show(ui, |ui| {
                                for place in locations {
                                    ui.label(egui::RichText::new(place).small());
                                }
                                for item in content {
                                    ui.label(egui::RichText::new(short(item, 3000)).monospace().small());
                                }
                                if !input.is_empty() {
                                    ui.label(egui::RichText::new(format!("input: {}", short(input, 3000))).monospace().small().weak());
                                }
                                if !output.is_empty() {
                                    ui.label(egui::RichText::new(format!("output: {}", short(output, 3000))).monospace().small().weak());
                                }
                            });
                            if !note.is_empty() {
                                header.header_response.on_hover_text(note);
                                ui.label(egui::RichText::new(format!("    {note}")).small().color(egui::Color32::from_rgb(120, 180, 240)));
                            }
                        }
                        Entry::Request { id, signature: placed } => {
                            let status = match &self.status {
                                Some(Ok(status)) => Some(status),
                                _ => None,
                            };
                            let current = status.and_then(|status| request(status, id));
                            egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(25, 45, 75)).inner_margin(10.0).show(ui, |ui| {
                                let Some((status, current)) = status.zip(current) else {
                                    ui.label(format!("Request {id}: gone from the model"));
                                    return;
                                };
                                let accepted = current["accepted"] == true;
                                let changed = !accepted && signature(status, current) != *placed;
                                let head = if accepted {
                                    format!("Request {id}: accepted")
                                } else if changed {
                                    format!("Request {id}: changed since, see further down")
                                } else {
                                    format!("Request {id}: waiting for you")
                                };
                                ui.label(egui::RichText::new(head).strong().size(15.0));
                                ui.label(egui::RichText::new(format!("You said: \"{}\"", current["words"].as_str().unwrap_or(""))).italics());
                                if let Some(restatement) = current["restatement"].as_str() {
                                    ui.add_space(4.0);
                                    ui.label(egui::RichText::new(restatement).size(14.0));
                                }
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("crabsim checks:").strong());
                                for line_id in current["expectations"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                                    let line = expectation(status, line_id);
                                    let text = line.and_then(|line| line["text"].as_str()).unwrap_or("?");
                                    ui.label(egui::RichText::new(format!("•  {text}")).monospace());
                                    if let Some(assumptions) = line.and_then(|line| line["assumptions"].as_str()) {
                                        ui.label(egui::RichText::new(format!("    {assumptions}")).small());
                                    }
                                }
                                if !accepted && !changed {
                                    ui.add_space(6.0);
                                    ui.horizontal(|row| {
                                        if row.add(egui::Button::new(egui::RichText::new("Accept").strong()).fill(egui::Color32::from_rgb(40, 110, 60))).on_hover_text("You agree: crabsim then judges these lines, and only you change them").clicked() {
                                            accept = Some(id.clone());
                                        }
                                    });
                                    let text = self.asking.entry(id.clone()).or_default();
                                    ui.horizontal(|row| {
                                        row.add(egui::TextEdit::singleline(text).hint_text("what should change").desired_width(260.0));
                                        if row.button("Ask for changes").clicked() && !text.trim().is_empty() {
                                            ask = Some((id.clone(), std::mem::take(text)));
                                        }
                                    });
                                }
                                if let Some(said) = self.card_said.get(id) {
                                    ui.label(egui::RichText::new(said).color(egui::Color32::from_rgb(240, 200, 80)));
                                }
                            });
                        }
                        Entry::Plan(entries) => {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.label(egui::RichText::new("Plan").strong());
                                for (content, status, priority) in entries {
                                    let mark = match status.as_str() {
                                        "completed" => "[x]",
                                        "in_progress" => "[~]",
                                        _ => "[ ]",
                                    };
                                    ui.label(format!("{mark} {content}  ({priority})"));
                                }
                            });
                        }
                        Entry::Permission { rpc, title, input, options, chosen } => {
                            egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(70, 55, 20)).show(ui, |ui| {
                                ui.label(egui::RichText::new(format!("The agent asks: {title}")).strong());
                                if !input.is_empty() {
                                    ui.label(egui::RichText::new(input).monospace().small());
                                }
                                match chosen {
                                    Some(chosen) => {
                                        ui.label(format!("answered: {chosen}"));
                                    }
                                    None => {
                                        ui.horizontal_wrapped(|row| {
                                            for (id, name, kind) in options {
                                                if row.button(name).on_hover_text(kind).clicked() {
                                                    answers.push((rpc.clone(), id.clone()));
                                                }
                                            }
                                        });
                                    }
                                }
                            });
                        }
                        Entry::Info(text) => {
                            ui.label(egui::RichText::new(short(text, 600)).small().weak());
                        }
                    }
                }
            });
        });

        for (rpc, option) in answers {
            for entry in &mut self.entries {
                if let Entry::Permission { rpc: asked, chosen, options, .. } = entry {
                    if *asked == rpc {
                        *chosen = options.iter().find(|(id, ..)| *id == option).map(|(_, name, _)| name.clone()).or(Some(option.clone()));
                    }
                }
            }
            self.write(json!({ "jsonrpc": "2.0", "id": rpc, "result": { "outcome": { "outcome": "selected", "optionId": option } } }));
        }
        if let Some(text) = to_send {
            self.prompt(text.clone(), Entry::User(text));
        }
        if let Some(id) = accept {
            self.accept(&id);
        }
        if let Some((id, text)) = ask {
            self.tell(format!("[crabsim] The user asks for changes to request {id}: {text}"));
        }
        if let (Some(id), Some(session)) = (mode, self.session.clone()) {
            self.current_mode = Some(id.clone());
            self.request("session/set_mode", json!({ "sessionId": session, "modeId": id }), Pending::SetMode);
        }
        if let Some(method) = login {
            self.request("authenticate", json!({ "methodId": method }), Pending::Authenticate);
        }
        if retry {
            self.notice = None;
            self.new_session();
        }
        if cancel {
            self.cancel();
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(agent) = &mut self.agent {
            let _ = agent.child.kill();
        }
    }
}
