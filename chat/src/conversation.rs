//! One conversation with a hosted agent over the Agent Client Protocol, version 1
//! (agentclientprotocol.com), as plain state with no I/O: lines from the agent go in through
//! `receive`, the user's actions through `send`, `cancel`, `answer` and the header's setters, and
//! the JSON-RPC messages for the agent come out of `outgoing`. What it holds is what the chat
//! shows: messages, thinking, tool calls by id across their updates, plans and permission cards,
//! and the header's mode, settings and context. JSON is read leniently, as the prototype did, so
//! a field an agent leaves out or adds changes nothing else.

use crate::permissions::{self, AgentOption, Choice, Decision, Operations, Whose};
use crate::words;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// The protocol version crabsim speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// What crabsim tells the agent about the chat, with the user's first message, and shows folded
/// at the top of the conversation, so nothing reaches the agent unseen. The process stays in
/// `crabsim-mcp`'s instructions, the same for agents inside and outside crabsim.
pub const NOTE: &str = "[crabsim] You are in the chat inside crabsim's window, beside the model the user has open. The crabsim MCP server is connected on the models folder, which is your working directory: change models only through its operations. The user sees every tool call you make, and answers crabsim's permission prompts in this chat.";

/// How the conversation is set up.
#[derive(Debug, Clone)]
pub struct Setup {
    /// The models folder: the agent's working directory.
    pub models: PathBuf,
    /// The `crabsim-mcp` the agent starts, with the models folder, under its own identity.
    pub mcp: PathBuf,
    pub operations: Operations,
}

/// Where the conversation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// The agent is starting: initialising, then opening its session.
    Starting,
    /// Waiting for the user.
    Ready,
    /// The agent works on a turn.
    Working,
    /// The agent ended, or never started, with why.
    Ended(String),
}

/// What became of a message the user sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// A turn of its own.
    Prompted,
    /// Into the agent's running turn, which it steers.
    Steered,
    /// Kept until the agent's turn ends, or its session opens.
    Queued,
    /// Not sent: it was empty, or the agent has ended.
    Not,
}

/// A tool call's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolStatus {
    fn read(text: &str) -> Option<ToolStatus> {
        Some(match text {
            "pending" => ToolStatus::Pending,
            "in_progress" => ToolStatus::InProgress,
            "completed" => ToolStatus::Completed,
            "failed" => ToolStatus::Failed,
            _ => return None,
        })
    }

    fn done(self) -> Option<bool> {
        match self {
            ToolStatus::Completed => Some(true),
            ToolStatus::Failed => Some(false),
            _ => None,
        }
    }
}

/// A tool call, kept by its id across its updates.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    /// The agent's title for it.
    pub title: String,
    /// read, edit, execute and so on, as the agent gives it.
    pub kind: String,
    pub status: ToolStatus,
    /// Whose it is, worked out from its names.
    pub whose: Whose,
    /// What it showed: text, diffs and terminals, each as text.
    pub content: Vec<String>,
    /// The files it touches, with a line where given.
    pub locations: Vec<String>,
    pub input: Value,
    pub output: Value,
    /// The agent's plumbing, such as loading its tools: kept, not shown.
    pub hidden: bool,
    /// What crabsim did about its permission, such as allowing a read-only operation itself.
    pub note: Option<String>,
}

impl ToolCall {
    /// Its one line: crabsim's operations in crabsim's words, the agent's own tools by the
    /// agent's title.
    pub fn line(&self) -> String {
        match &self.whose {
            Whose::Crabsim { operation, .. } => words::line(operation, &self.input, self.status.done()),
            Whose::Agent if self.title.is_empty() => "A tool call".to_string(),
            Whose::Agent => self.title.clone(),
        }
    }
}

/// A step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub content: String,
    /// pending, in_progress or completed.
    pub status: String,
    pub priority: String,
}

impl PlanStep {
    pub fn done(&self) -> bool {
        self.status == "completed"
    }
}

/// A permission the agent asks for, as a card in the chat.
#[derive(Debug, Clone, PartialEq)]
pub struct Permission {
    /// The agent's JSON-RPC id for the request, answered with it.
    pub request: Value,
    /// The tool call it is for.
    pub tool_call: Option<String>,
    pub whose: Whose,
    /// What it asks, in crabsim's words for its own operations and the agent's for its own.
    pub title: String,
    /// What it would do, a line each: an `edit_model` batch's changes one a line.
    pub details: Vec<String>,
    pub choices: Vec<Choice>,
    /// What the user chose, or "Cancelled", once answered.
    pub answer: Option<String>,
}

/// What the conversation shows, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// What crabsim tells the agent about the chat, folded at the top.
    Note(String),
    /// The user's message, `steered` when it went into a running turn.
    User { text: String, steered: bool },
    /// The agent's message, in markdown, built up from its chunks.
    Agent { message: Option<String>, text: String },
    /// The agent's thinking, shown folded.
    Thought { message: Option<String>, text: String },
    Tool(ToolCall),
    Plan(Vec<PlanStep>),
    Permission(Permission),
    /// crabsim's line about the conversation, such as the turn being stopped.
    Info(String),
}

/// One choice of a menu in the header, such as a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub value: String,
    pub name: String,
    pub description: String,
}

/// A setting the agent offers, such as model or effort, as a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub id: String,
    pub name: String,
    /// model, thought_level, mode or the like, as the agent gives it.
    pub category: String,
    pub current: String,
    pub items: Vec<MenuItem>,
    /// The protocol's older way: `session/set_model`, not `session/set_config_option`.
    pub legacy_model: bool,
}

/// How much of the agent's context is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Context {
    pub used: u64,
    pub size: u64,
    /// The agent's estimate of the cost so far, such as "0.42 USD".
    pub cost: Option<String>,
}

fn thousands(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1e6)
    } else if tokens >= 1000 {
        format!("{}k", (tokens as f64 / 1000.0).round())
    } else {
        tokens.to_string()
    }
}

impl Context {
    /// Such as "Context 45k of 200k (23%)".
    pub fn text(&self) -> String {
        let share = if self.size > 0 { format!(" ({}%)", (self.used as f64 * 100.0 / self.size as f64).round()) } else { String::new() };
        format!("Context {} of {}{share}", thousands(self.used), thousands(self.size))
    }
}

/// The header: who the agent is and what it offers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    /// Such as "Claude Code 0.113.0".
    pub agent: Option<String>,
    /// The name it gives itself in `agentInfo`, which tells whether it steers.
    pub agent_name: String,
    pub title: Option<String>,
    pub modes: Vec<MenuItem>,
    pub mode: Option<String>,
    /// Every setting it offers, as menus.
    pub settings: Vec<Setting>,
    pub context: Option<Context>,
    /// Its slash commands, with what each does.
    pub commands: Vec<(String, String)>,
    /// A message sent while it works goes into the running turn.
    pub steers: bool,
}

/// The agents known to take a prompt sent during a turn into that turn: Claude's ACP adapter, as
/// the design round found. Others get the message once their turn ends.
const STEERING_AGENTS: [&str; 2] = ["claude-agent-acp", "claude-code-acp"];

#[derive(Debug, Clone)]
enum Asked {
    Initialize,
    NewSession,
    Prompt,
    SetMode { before: Option<String> },
    SetSetting { id: String, before: String },
}

/// One conversation.
#[derive(Debug)]
pub struct Conversation {
    setup: Setup,
    next_id: u64,
    asked: HashMap<u64, Asked>,
    outbox: Vec<Value>,
    phase: Phase,
    session: Option<String>,
    header: Header,
    entries: Vec<Entry>,
    tools: HashMap<String, usize>,
    /// The prompts the agent hasn't answered, by id: while any is, it works.
    prompts: HashSet<u64>,
    queued: Vec<String>,
    note_sent: bool,
    cancelling: bool,
    /// crabsim's changing operations the user allowed for this conversation.
    allowed: HashSet<String>,
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn items(list: &Value, value_key: &str) -> Vec<MenuItem> {
    let mut found = Vec::new();
    for item in list.as_array().into_iter().flatten() {
        // A group of options, flattened.
        if item.get("options").is_some() {
            found.extend(items(&item["options"], value_key));
            continue;
        }
        found.push(MenuItem { value: text_of(&item[value_key]), name: item["name"].as_str().map_or_else(|| text_of(&item[value_key]), str::to_string), description: text_of(&item["description"]) });
    }
    found
}

/// A content block as text: text as it is, anything else named.
fn block_text(block: &Value) -> String {
    match block["type"].as_str() {
        Some("text") => text_of(&block["text"]),
        Some("resource_link") => format!("[{}]", block["uri"].as_str().unwrap_or("a link")),
        Some(other) => format!("[{other}]"),
        None => block.as_str().map_or_else(|| block.to_string(), str::to_string),
    }
}

/// A tool call's content item as text.
fn tool_content(item: &Value) -> String {
    match item["type"].as_str() {
        Some("content") => block_text(&item["content"]),
        Some("diff") => {
            let old: Vec<&str> = item["oldText"].as_str().unwrap_or_default().lines().collect();
            let new: Vec<&str> = item["newText"].as_str().unwrap_or_default().lines().collect();
            let mut shown = format!("Changes to {}\n", item["path"].as_str().unwrap_or("a file"));
            for line in old.iter().filter(|line| !new.contains(line)) {
                shown += &format!("- {line}\n");
            }
            for line in new.iter().filter(|line| !old.contains(line)) {
                shown += &format!("+ {line}\n");
            }
            shown
        }
        Some("terminal") => format!("A terminal ({})", item["terminalId"].as_str().unwrap_or("?")),
        _ => item.to_string(),
    }
}

impl Conversation {
    /// A conversation, with its note at the top and the agent's initialisation queued.
    pub fn new(setup: Setup) -> Conversation {
        let mut conversation = Conversation {
            setup,
            next_id: 1,
            asked: HashMap::new(),
            outbox: Vec::new(),
            phase: Phase::Starting,
            session: None,
            header: Header::default(),
            entries: vec![Entry::Note(NOTE.to_string())],
            tools: HashMap::new(),
            prompts: HashSet::new(),
            queued: Vec::new(),
            note_sent: false,
            cancelling: false,
            allowed: HashSet::new(),
        };
        conversation.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "crabsim", "title": "crabsim", "version": env!("CARGO_PKG_VERSION") }
            }),
            Asked::Initialize,
        );
        conversation
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The agent works on a turn.
    pub fn working(&self) -> bool {
        self.phase == Phase::Working
    }

    /// Stop was asked for, and the agent hasn't ended its turn yet.
    pub fn cancelling(&self) -> bool {
        self.cancelling
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The tool call `id`.
    pub fn tool(&self, id: &str) -> Option<&ToolCall> {
        match self.entries.get(*self.tools.get(id)?) {
            Some(Entry::Tool(call)) => Some(call),
            _ => None,
        }
    }

    /// The messages waiting for the agent's turn to end, or its session to open.
    pub fn queued(&self) -> &[String] {
        &self.queued
    }

    /// The permission cards not answered yet, by their place in `entries`.
    pub fn open_permissions(&self) -> Vec<usize> {
        self.entries.iter().enumerate().filter(|(_, entry)| matches!(entry, Entry::Permission(permission) if permission.answer.is_none())).map(|(at, _)| at).collect()
    }

    /// The messages for the agent since last asked, in order.
    pub fn outgoing(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.outbox)
    }

    fn request(&mut self, method: &str, params: Value, asked: Asked) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.asked.insert(id, asked);
        self.outbox.push(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn reply(&mut self, id: &Value, result: Value) {
        self.outbox.push(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn info(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::Info(text.into()));
    }

    // The user's actions.

    /// Sends the user's message: a turn of its own while the agent waits, into its running turn
    /// where it steers, and otherwise kept until its turn ends.
    pub fn send(&mut self, text: &str) -> Sent {
        let text = text.trim();
        if text.is_empty() || matches!(self.phase, Phase::Ended(_)) {
            return Sent::Not;
        }
        match self.phase {
            Phase::Ready => {
                self.prompt(text.to_string(), false);
                Sent::Prompted
            }
            Phase::Working if self.header.steers && !self.cancelling => {
                self.prompt(text.to_string(), true);
                Sent::Steered
            }
            _ => {
                self.queued.push(text.to_string());
                Sent::Queued
            }
        }
    }

    fn prompt(&mut self, text: String, steered: bool) {
        let Some(session) = self.session.clone() else { return };
        let mut blocks = Vec::new();
        if !self.note_sent {
            blocks.push(json!({ "type": "text", "text": NOTE }));
            self.note_sent = true;
        }
        blocks.push(json!({ "type": "text", "text": text }));
        self.entries.push(Entry::User { text, steered });
        let id = self.request("session/prompt", json!({ "sessionId": session, "prompt": blocks }), Asked::Prompt);
        self.prompts.insert(id);
        self.phase = Phase::Working;
    }

    /// Stops the agent's turn, Stop or Esc: the agent is told, its open permission prompts are
    /// answered as cancelled, and the messages waiting for its turn to end are given back, joined,
    /// for the user to send again or not.
    pub fn cancel(&mut self) -> String {
        let back = std::mem::take(&mut self.queued).join("\n\n");
        if !self.working() {
            return back;
        }
        if let Some(session) = self.session.clone() {
            self.outbox.push(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } }));
        }
        self.cancelling = true;
        for at in self.open_permissions() {
            if let Entry::Permission(permission) = &mut self.entries[at] {
                permission.answer = Some("Cancelled".to_string());
                let request = permission.request.clone();
                self.reply(&request, json!({ "outcome": { "outcome": "cancelled" } }));
            }
        }
        back
    }

    /// Answers the permission card at `at` in `entries` with its choice `choice`.
    pub fn answer(&mut self, at: usize, choice: usize) -> Result<(), String> {
        let Some(Entry::Permission(permission)) = self.entries.get_mut(at) else { return Err("there is no permission there".to_string()) };
        if permission.answer.is_some() {
            return Err("it is answered already".to_string());
        }
        let Some(chosen) = permission.choices.get(choice).cloned() else { return Err("there is no such choice".to_string()) };
        permission.answer = Some(chosen.label.clone());
        let request = permission.request.clone();
        if let (true, Whose::Crabsim { operation, .. }) = (chosen.for_conversation, &permission.whose) {
            self.allowed.insert(operation.clone());
        }
        self.reply(&request, json!({ "outcome": { "outcome": "selected", "optionId": chosen.option } }));
        Ok(())
    }

    /// Whether the user allowed crabsim's `operation` for this conversation.
    pub fn allowed_for_conversation(&self, operation: &str) -> bool {
        self.allowed.contains(operation)
    }

    /// Switches the agent's mode, such as to plan.
    pub fn set_mode(&mut self, mode: &str) {
        let Some(session) = self.session.clone() else { return };
        let before = self.header.mode.replace(mode.to_string());
        self.request("session/set_mode", json!({ "sessionId": session, "modeId": mode }), Asked::SetMode { before });
    }

    /// Sets one of the agent's settings, such as its model or effort, to `value`.
    pub fn set_setting(&mut self, id: &str, value: &str) {
        let Some(session) = self.session.clone() else { return };
        let Some(setting) = self.header.settings.iter_mut().find(|setting| setting.id == id) else { return };
        let before = std::mem::replace(&mut setting.current, value.to_string());
        let asked = Asked::SetSetting { id: id.to_string(), before };
        if setting.legacy_model {
            self.request("session/set_model", json!({ "sessionId": session, "modelId": value }), asked);
        } else {
            self.request("session/set_config_option", json!({ "sessionId": session, "configId": id, "value": value }), asked);
        }
    }

    // What the agent sends.

    /// The agent's process ended, or couldn't start, with why.
    pub fn ended(&mut self, why: impl Into<String>) {
        if matches!(self.phase, Phase::Ended(_)) {
            return;
        }
        let why = why.into();
        for at in self.open_permissions() {
            if let Entry::Permission(permission) = &mut self.entries[at] {
                permission.answer = Some("The agent ended".to_string());
            }
        }
        self.prompts.clear();
        self.cancelling = false;
        self.info(why.clone());
        self.phase = Phase::Ended(why);
    }

    /// A line from the agent: one JSON-RPC message.
    pub fn receive(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else { return };
        match (message["method"].as_str(), message.get("id")) {
            (Some(method), Some(id)) => {
                let id = id.clone();
                self.asks(method, &id, &message["params"]);
            }
            (Some("session/update"), None) => self.update(&message["params"]["update"]),
            (Some(_), None) => {}
            (None, Some(id)) => self.response(id.as_u64().unwrap_or(0), &message),
            (None, None) => {}
        }
    }

    fn response(&mut self, id: u64, message: &Value) {
        let Some(asked) = self.asked.remove(&id) else { return };
        if let Some(error) = message.get("error") {
            let said = error["message"].as_str().map_or_else(|| error.to_string(), str::to_string);
            match asked {
                Asked::Initialize => self.ended(format!("The agent couldn't start: {said}")),
                Asked::NewSession => self.ended(format!("The agent couldn't open a session: {said}. If it needs a login, log in through the agent's own login first, then open the chat again.")),
                Asked::Prompt => {
                    self.info(format!("The agent refused the message: {said}"));
                    self.turn_ended(id);
                }
                Asked::SetMode { before } => {
                    self.header.mode = before;
                    self.info(format!("The agent didn't switch its mode: {said}"));
                }
                Asked::SetSetting { id, before } => {
                    if let Some(setting) = self.header.settings.iter_mut().find(|setting| setting.id == id) {
                        setting.current = before;
                    }
                    self.info(format!("The agent didn't change the setting: {said}"));
                }
            }
            return;
        }
        let result = &message["result"];
        match asked {
            Asked::Initialize => {
                let info = &result["agentInfo"];
                self.header.agent_name = text_of(&info["name"]);
                let name = info["title"].as_str().or(info["name"].as_str()).unwrap_or("The agent");
                self.header.agent = Some(format!("{name} {}", info["version"].as_str().unwrap_or_default()).trim().to_string());
                let named = |known: &str| self.header.agent_name.contains(known);
                self.header.steers = result["agentCapabilities"]["_meta"]["steering"] == true || STEERING_AGENTS.iter().any(|known| named(known));
                if result["protocolVersion"].as_u64().is_some_and(|version| version != PROTOCOL_VERSION) {
                    self.info(format!("The agent speaks protocol version {}; crabsim speaks {PROTOCOL_VERSION}", result["protocolVersion"]));
                }
                let models = self.setup.models.display().to_string();
                let server = json!({ "name": "crabsim", "command": self.setup.mcp.display().to_string(), "args": ["--models", models], "env": [] });
                self.request("session/new", json!({ "cwd": models, "mcpServers": [server] }), Asked::NewSession);
            }
            Asked::NewSession => {
                self.session = result["sessionId"].as_str().map(str::to_string);
                self.header.modes = items(&result["modes"]["availableModes"], "id");
                self.header.mode = result["modes"]["currentModeId"].as_str().map(str::to_string);
                self.read_settings(&result["configOptions"]);
                // The older way of offering models, where the agent gives no setting for them.
                if !self.header.settings.iter().any(|setting| setting.category == "model") && result["models"].is_object() {
                    let models = &result["models"];
                    self.header.settings.push(Setting {
                        id: "model".to_string(),
                        name: "Model".to_string(),
                        category: "model".to_string(),
                        current: text_of(&models["currentModelId"]),
                        items: items(&models["availableModels"], "modelId"),
                        legacy_model: true,
                    });
                }
                self.phase = Phase::Ready;
                self.send_queued();
            }
            Asked::Prompt => {
                match result["stopReason"].as_str().unwrap_or("end_turn") {
                    "end_turn" => {}
                    "cancelled" => self.info("Stopped"),
                    "max_tokens" => self.info("The agent stopped: it reached the most it may write in one turn"),
                    "max_turn_requests" => self.info("The agent stopped: it reached the most requests it may make in one turn"),
                    "refusal" => self.info("The agent refused to carry on"),
                    other => self.info(format!("The agent stopped: {other}")),
                }
                self.turn_ended(id);
            }
            Asked::SetMode { .. } => {}
            Asked::SetSetting { .. } => self.read_settings(&result["configOptions"]),
        }
    }

    fn read_settings(&mut self, options: &Value) {
        let Some(options) = options.as_array() else { return };
        let legacy: Vec<Setting> = self.header.settings.iter().filter(|setting| setting.legacy_model).cloned().collect();
        self.header.settings = options
            .iter()
            .map(|option| Setting {
                id: text_of(&option["id"]),
                name: option["name"].as_str().map_or_else(|| text_of(&option["id"]), str::to_string),
                category: text_of(&option["category"]),
                current: option["currentValue"].as_str().map_or_else(|| option["currentValue"].to_string(), str::to_string),
                items: items(&option["options"], "value"),
                legacy_model: false,
            })
            .collect();
        if !self.header.settings.iter().any(|setting| setting.category == "model") {
            self.header.settings.extend(legacy);
        }
    }

    fn turn_ended(&mut self, prompt: u64) {
        self.prompts.remove(&prompt);
        if self.prompts.is_empty() && self.phase == Phase::Working {
            self.phase = Phase::Ready;
            self.cancelling = false;
            self.send_queued();
        }
    }

    /// The messages kept for the end of a turn go as one turn.
    fn send_queued(&mut self) {
        if !self.queued.is_empty() && self.phase == Phase::Ready {
            let text = std::mem::take(&mut self.queued).join("\n\n");
            self.prompt(text, false);
        }
    }

    /// A request from the agent: a permission, or something crabsim doesn't offer.
    fn asks(&mut self, method: &str, id: &Value, params: &Value) {
        if method != "session/request_permission" {
            self.outbox.push(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("crabsim doesn't offer {method}") } }));
            return;
        }
        let call = &params["toolCall"];
        let tool_call = call["toolCallId"].as_str().map(str::to_string);
        if tool_call.is_some() {
            self.tool_update(call);
        }
        let known = tool_call.as_deref().and_then(|id| self.tool(id)).cloned();
        let whose = known.as_ref().map_or_else(|| permissions::whose(call, &self.setup.operations), |known| known.whose.clone());
        let input = if call["rawInput"].is_null() { known.as_ref().map_or(Value::Null, |known| known.input.clone()) } else { call["rawInput"].clone() };
        let options = AgentOption::list(params);
        let allowed = |operation: &str| self.allowed.contains(operation);
        match permissions::decide(&whose, &options, &allowed) {
            Decision::Allow { option, why } => {
                self.reply(id, json!({ "outcome": { "outcome": "selected", "optionId": option } }));
                if let Some(Entry::Tool(call)) = tool_call.and_then(|call| self.tools.get(&call).copied()).and_then(|at| self.entries.get_mut(at)) {
                    call.note = Some(why);
                }
            }
            Decision::Ask(choices) => {
                let (title, details) = match &whose {
                    Whose::Crabsim { operation, .. } => (words::asking(operation, &input), words::details(operation, &input)),
                    Whose::Agent => {
                        let title = call["title"].as_str().map(str::to_string).or_else(|| known.as_ref().map(|known| known.title.clone())).filter(|title| !title.is_empty()).unwrap_or_else(|| "The agent asks to use a tool".to_string());
                        let content: Vec<String> = known.as_ref().map(|known| known.content.clone()).unwrap_or_default();
                        (title, if content.is_empty() { words::fields(&input) } else { content })
                    }
                };
                self.entries.push(Entry::Permission(Permission { request: id.clone(), tool_call: call["toolCallId"].as_str().map(str::to_string), whose, title, details, choices, answer: None }));
            }
        }
    }

    fn update(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => self.chunk(false, update),
            "agent_thought_chunk" => self.chunk(true, update),
            "tool_call" | "tool_call_update" => self.tool_update(update),
            "plan" => {
                let steps: Vec<PlanStep> = update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| PlanStep { content: text_of(&step["content"]), status: text_of(&step["status"]), priority: text_of(&step["priority"]) })
                    .collect();
                // A plan replaces the one of the same turn.
                let turn = self.entries.iter().rposition(|entry| matches!(entry, Entry::User { .. })).map_or(0, |at| at + 1);
                match self.entries[turn..].iter().position(|entry| matches!(entry, Entry::Plan(_))) {
                    Some(at) => self.entries[turn + at] = Entry::Plan(steps),
                    None => self.entries.push(Entry::Plan(steps)),
                }
            }
            "available_commands_update" => {
                self.header.commands = update["availableCommands"].as_array().into_iter().flatten().map(|command| (text_of(&command["name"]), text_of(&command["description"]))).collect();
            }
            "current_mode_update" => self.header.mode = update["currentModeId"].as_str().map(str::to_string),
            "config_option_update" => self.read_settings(&update["configOptions"]),
            "session_info_update" => {
                if let Some(title) = update["title"].as_str() {
                    self.header.title = Some(title.to_string());
                }
            }
            "usage_update" => {
                let cost = update["cost"]["amount"].as_f64().map(|amount| format!("{amount:.2} {}", update["cost"]["currency"].as_str().unwrap_or_default()).trim().to_string());
                self.header.context = Some(Context { used: update["used"].as_u64().unwrap_or(0), size: update["size"].as_u64().unwrap_or(0), cost });
            }
            // The user's own messages come back only when a session is loaded, and others are
            // what this client doesn't show.
            _ => {}
        }
    }

    fn chunk(&mut self, thought: bool, update: &Value) {
        let text = block_text(&update["content"]);
        let message = update["messageId"].as_str().map(str::to_string);
        match self.entries.last_mut() {
            Some(Entry::Thought { message: last, text: so_far }) if thought && *last == message => so_far.push_str(&text),
            Some(Entry::Agent { message: last, text: so_far }) if !thought && *last == message => so_far.push_str(&text),
            _ if thought => self.entries.push(Entry::Thought { message, text }),
            _ => self.entries.push(Entry::Agent { message, text }),
        }
    }

    /// A tool call or its update, merged into the call of its id.
    fn tool_update(&mut self, update: &Value) {
        let id = update["toolCallId"].as_str().unwrap_or("?").to_string();
        let at = match self.tools.get(&id) {
            Some(&at) => at,
            None => {
                self.entries.push(Entry::Tool(ToolCall {
                    id: id.clone(),
                    title: String::new(),
                    kind: String::new(),
                    status: ToolStatus::Pending,
                    whose: Whose::Agent,
                    content: Vec::new(),
                    locations: Vec::new(),
                    input: Value::Null,
                    output: Value::Null,
                    hidden: false,
                    note: None,
                }));
                self.tools.insert(id, self.entries.len() - 1);
                self.entries.len() - 1
            }
        };
        let operations = self.setup.operations.clone();
        let Entry::Tool(call) = &mut self.entries[at] else { return };
        if let Some(title) = update["title"].as_str() {
            call.title = title.to_string();
        }
        if let Some(kind) = update["kind"].as_str() {
            call.kind = kind.to_string();
        }
        if let Some(status) = update["status"].as_str().and_then(ToolStatus::read) {
            call.status = status;
        }
        if let Some(content) = update["content"].as_array() {
            call.content = content.iter().map(tool_content).collect();
        }
        if let Some(locations) = update["locations"].as_array() {
            call.locations = locations.iter().map(|place| format!("{}{}", place["path"].as_str().unwrap_or_default(), place["line"].as_u64().map(|line| format!(":{line}")).unwrap_or_default())).collect();
        }
        if !update["rawInput"].is_null() {
            call.input = update["rawInput"].clone();
        }
        if !update["rawOutput"].is_null() {
            call.output = update["rawOutput"].clone();
        }
        // Its names may come in a later update: once crabsim's or plumbing, it stays so.
        if call.whose == Whose::Agent {
            call.whose = permissions::whose(update, &operations);
        }
        call.hidden |= permissions::is_plumbing(update);
    }
}
