//! One conversation with a hosted agent over the Agent Client Protocol, version 1
//! (agentclientprotocol.com), as plain state with no I/O: lines from the agent go in through
//! `receive`, the user's actions through `send`, `cancel`, `answer` and the header's setters, and
//! the JSON-RPC messages for the agent come out of `outgoing`. What it holds is what the chat
//! shows: messages, thinking, tool calls by id across their updates, plans and permission cards,
//! and the header's mode, settings and context. JSON is read leniently, as the prototype did, so
//! a field an agent leaves out or adds changes nothing else.

use crate::link::plain;
use crate::login::{Login, LoginCard, LoginKind, LoginState, TerminalLogin};
use crate::permissions::{self, option_of, AgentOption, Choice, Decision, Operations, Whose};
use crate::requests::{self, Answer, RequestCard, Standing};
use crate::words;
use crabsim_catalogue::McpServer;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The protocol version crabsim speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// The JSON-RPC code ACP gives an agent's refusal for want of a login.
const AUTH_REQUIRED: i64 = -32000;

/// What crabsim tells the agent about the chat, with the user's first message, and shows folded
/// at the top of the conversation, so nothing reaches the agent unseen. The process stays in
/// `crabsim-mcp`'s instructions, the same for agents inside and outside crabsim.
pub const NOTE: &str = "[crabsim] You are in the chat inside crabsim's window, beside the model the user has open. The crabsim MCP server is connected on the models folder, which is your working directory: change models only through its operations. The user sees every tool call you make, and answers crabsim's permission prompts in this chat. Your requests show as cards in this chat, where the user answers them: when one waits for the user's answer, say so in a line and end your turn, rather than calling wait_for_answer. crabsim then sends you the answer in a message of its own starting with [crabsim]. The user can send messages while you work, which reach you inside your turn: answer each one in your next message to the user, even when it needs nothing done.";

/// The part of `NOTE` that a crabsim file's project has otherwise (`Project::note`).
const NOTE_ON_FOLDER: &str = "The crabsim MCP server is connected on the models folder, which is your working directory: change models only through its operations.";

/// What the agent works on (ADR 0049).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Project {
    /// A models folder, where the agent works.
    Folder(PathBuf),
    /// A crabsim file. The agent works in crabsim's folder for it on this computer, never where the
    /// file lies: that may be the user's downloads, whose files an agent would take for the
    /// project's own, with instructions and settings for it among them.
    File { file: PathBuf, work: PathBuf },
}

impl Project {
    /// The project a catalogue is open on.
    pub fn of(folder: &crabsim_catalogue::ModelsFolder) -> Project {
        match folder.crabsim_file() {
            Some(file) => Project::File { file: plain(file), work: plain(&folder.crabsim_folder()) },
            None => Project::Folder(plain(folder.root())),
        }
    }

    /// Where the agent runs, and by which it lists its earlier conversations.
    pub fn working_directory(&self) -> &Path {
        match self {
            Project::Folder(folder) => folder,
            Project::File { work, .. } => work,
        }
    }

    /// Where the agent named `name` has its drafts.
    fn drafts(&self, name: &str) -> PathBuf {
        let crabsim = match self {
            Project::Folder(folder) => folder.join(crabsim_catalogue::CRABSIM_FOLDER),
            Project::File { work, .. } => work.clone(),
        };
        crabsim_catalogue::drafts_folder_in(&crabsim, name)
    }

    /// The arguments that open it, of `crabsim-mcp` and of the CLI's commands alike.
    fn arguments(&self) -> [String; 2] {
        match self {
            Project::Folder(folder) => ["--models".to_string(), folder.display().to_string()],
            Project::File { file, .. } => ["--file".to_string(), file.display().to_string()],
        }
    }

    /// `NOTE` for this project.
    pub fn note(&self) -> String {
        let Project::File { file, .. } = self else { return NOTE.to_string() };
        let file = file.display();
        NOTE.replace(NOTE_ON_FOLDER, &format!("The crabsim MCP server is connected on the user's project, the crabsim file {file}: change models only through its operations. Your working directory is crabsim's folder for that file on this computer, which `.crabsim/` stands for. CSV files for code and tables lie beside the crabsim file. The `crabsim` CLI takes `--file \"{file}\"`."))
    }
}

/// How the conversation is set up.
#[derive(Debug, Clone)]
pub struct Setup {
    pub project: Project,
    /// The `crabsim-mcp` the agent starts, on the project, under its own identity.
    pub mcp: PathBuf,
    pub operations: Operations,
    /// The first message, with the user's `agents.md` in full (ADR 0035,
    /// `crabsim_catalogue::FirstMessage::in_full`): appended to the agent's own system prompt where
    /// it offers that, and otherwise sent with the user's first message, after crabsim's note.
    pub first_message: String,
    /// The agent profile chosen (ADR 0035, spec issue 254, PR 3): which built-in tools, which of
    /// crabsim's operations and which other MCP servers the agent has, those of Settings with them
    /// (spec issue 417). `None` is crabsim's own without any, which leaves the agent all of its
    /// tools and crabsim's.
    pub profile: Option<crabsim_catalogue::Profile>,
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
    /// The agent refused a session until the user logs in, through one of its logins on a card.
    LoggingIn,
    /// The agent ended, or never started, with why.
    Ended(String),
}

/// What became of a message the user sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// A turn of its own.
    Prompted,
    /// Kept by crabsim, so the user can still take it back (`withdraw`): until the agent's next
    /// step where it steers, then sent into its running turn, and otherwise until its turn ends,
    /// or its session opens.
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

impl ToolCall {
    /// The runs a call of crabsim's `start_run` or `run_scenarios` started or gave, read from its
    /// output, for their progress (spec issue 174, PR 6): `start_run`'s run and those of the
    /// scenarios checked first, `run_scenarios`' runs.
    pub fn runs(&self) -> Vec<String> {
        let Whose::Crabsim { operation, .. } = &self.whose else { return Vec::new() };
        if operation != "start_run" && operation != "run_scenarios" {
            return Vec::new();
        }
        let outputs = std::iter::once(self.output.clone()).chain(self.content.iter().filter_map(|text| serde_json::from_str::<Value>(text).ok()));
        for output in outputs.filter(Value::is_object) {
            let mut runs: Vec<String> = output["run"].as_str().map(str::to_string).into_iter().collect();
            for key in ["checks", "runs"] {
                runs.extend(output[key].as_array().into_iter().flatten().filter_map(|of| of["run"].as_str()).map(str::to_string));
            }
            if !runs.is_empty() {
                return runs;
            }
        }
        Vec::new()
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

/// What goes with a message (spec issue 174, PR 2): the model open in crabsim's window and the
/// objects selected on its canvas, as chips the user can take off.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attached {
    pub model: Option<String>,
    pub objects: Vec<String>,
}

/// "A", "A and B", "A, B and C".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl Attached {
    /// What `said` wrote, read back, as an earlier conversation replays it: none for other text.
    pub fn read(said: &str) -> Option<Attached> {
        let has = said.strip_prefix("[crabsim] In crabsim's window the user has ")?.strip_suffix('.')?;
        let names = |list: &str| -> Vec<String> {
            let (rest, last) = list.rsplit_once(" and ").unwrap_or(("", list));
            rest.split(", ").filter(|name| !name.is_empty()).chain([last]).map(str::to_string).collect()
        };
        if let Some((model, selected)) = has.split_once(" open, with ") {
            return Some(Attached { model: Some(model.to_string()), objects: names(selected.strip_suffix(" selected")?) });
        }
        if let Some(model) = has.strip_suffix(" open") {
            return Some(Attached { model: Some(model.to_string()), objects: Vec::new() });
        }
        Some(Attached { model: None, objects: names(has.strip_suffix(" selected")?) })
    }

    pub fn is_empty(&self) -> bool {
        self.model.is_none() && self.objects.is_empty()
    }

    /// As crabsim tells the agent, in a block of its own before the user's words: none when
    /// nothing goes with the message.
    pub fn said(&self) -> Option<String> {
        let selected = if self.objects.is_empty() { String::new() } else { format!(", with {} selected", listed(&self.objects)) };
        match &self.model {
            Some(model) => Some(format!("[crabsim] In crabsim's window the user has {model} open{selected}.")),
            None if self.objects.is_empty() => None,
            None => Some(format!("[crabsim] In crabsim's window the user has {} selected.", listed(&self.objects))),
        }
    }
}

/// What the conversation shows, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// What crabsim tells the agent about the chat, folded at the top.
    Note(String),
    /// The user's message, `steered` when it went into a running turn, with what went with it;
    /// `waits` while a steered message waits for the agent to take it in (spec issue 174, PR 6).
    User { text: String, steered: bool, attached: Attached, waits: bool },
    /// The agent's message, in markdown, built up from its chunks.
    Agent { message: Option<String>, text: String },
    /// The agent's thinking, shown folded.
    Thought { message: Option<String>, text: String },
    Tool(ToolCall),
    Plan(Vec<PlanStep>),
    Permission(Permission),
    /// A request of the agent's, as a card with the user's three answers.
    Request(RequestCard),
    /// A message crabsim sent the agent as a turn of its own, such as the user's answers.
    Crabsim(String),
    /// The agent's logins, offered when it refused a session or a message for want of one.
    Login(LoginCard),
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

/// Tokens as the chat shows them: "45k", "1.0M".
pub fn thousands(tokens: u64) -> String {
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
    /// Its own commands, which a message starting with `/` gives it.
    pub commands: Vec<SlashCommand>,
    /// A message sent while it works goes into the running turn.
    pub steers: bool,
    /// Whether the agent takes text appended to its own system prompt (`systemPrompt` in `append`
    /// mode), where the first message then goes.
    pub appends: bool,
    /// Whether the agent lets crabsim choose its built-in tools, as a profile's `tools` names them.
    pub chooses_tools: bool,
}

/// One of the agent's own commands, such as Copilot's `/model`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashCommand {
    /// Without its `/`.
    pub name: String,
    pub description: String,
    /// What it takes after its name, such as "model", if anything.
    pub hint: Option<String>,
}

/// Whether a message gives the agent one of its own commands: it starts with `/`, which an agent
/// reads only at the very start of what it is sent, so it goes alone.
pub fn is_command(text: &str) -> bool {
    text.trim_start().starts_with('/')
}

/// The agents known to take a prompt sent during a turn into that turn: Claude's ACP adapter, as
/// the design round found. Others get the message once their turn ends.
const STEERING_AGENTS: [&str; 2] = ["claude-agent-acp", "claude-code-acp"];

/// Agents known to take `systemPrompt` in `append` mode without advertising it: Claude's adapter
/// 0.115 advertises only `override` but appends to Claude Code's own prompt.
const APPENDING_AGENTS: [&str; 2] = STEERING_AGENTS;

/// Agents that let crabsim choose their built-in tools: Claude's adapter, through
/// `_meta.claudeCode.options.tools`, which it passes on to Claude Code.
const TOOL_CHOOSING_AGENTS: [&str; 2] = STEERING_AGENTS;

/// What Claude Code needs among its built-in tools to reach MCP tools it defers, such as crabsim's,
/// so a profile's list of built-in tools never leaves crabsim out.
const CLAUDE_PLUMBING: [&str; 1] = ["ToolSearch"];

/// What the chat says when the MCP servers in Settings changed while a conversation is open.
pub const SERVERS_CHANGED: &str = "The MCP servers in Settings changed. This conversation keeps the tools it started with; a new one gets the change.";

/// What the chat says when a profile names built-in tools and the agent doesn't let crabsim choose them.
pub const TOOLS_NOT_CHOSEN: &str = "This agent doesn't let crabsim choose its built-in tools. Only its MCP tools follow the profile.";

#[derive(Debug, Clone)]
enum Asked {
    Initialize,
    NewSession,
    Authenticate,
    Prompt,
    SetMode { before: Option<String> },
    SetSetting { id: String, before: String },
    /// A page of the earlier conversations: the first, or the next after `cursor`.
    List { more: bool },
    /// An earlier conversation, its history replayed, or only resumed.
    Load { earlier: Earlier },
    Resume { earlier: Earlier },
}

/// An earlier conversation the agent keeps, which the chat can open again (spec issue 174, PR 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    /// The agent's id for it.
    pub id: String,
    /// The agent's title, if it gave one.
    pub title: Option<String>,
    /// When it was last active, as the agent gives it (ISO 8601).
    pub updated_at: Option<String>,
}

impl Earlier {
    /// Its name in the list: the agent's title, or, where the agent named it by crabsim's note,
    /// as Claude's adapter does a conversation it hasn't titled, the day it was last active.
    pub fn name(&self) -> String {
        match self.title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() && !title.starts_with("[crabsim]") => title.to_string(),
            _ => match self.updated_at.as_deref().and_then(seconds_of) {
                Some(seconds) => format!("A conversation of {}", day_of(seconds)),
                None => "An earlier conversation".to_string(),
            },
        }
    }

    /// How long ago it was last active, at `now` in seconds since 1970: "just now", "5 min ago",
    /// "2 h ago", "6 d ago", or the day for one over a month ago.
    pub fn ago(&self, now: i64) -> Option<String> {
        let then = seconds_of(self.updated_at.as_deref()?)?;
        let past = (now - then).max(0);
        Some(match past {
            0..60 => "just now".to_string(),
            60..3600 => format!("{} min ago", past / 60),
            3600..86_400 => format!("{} h ago", past / 3600),
            86_400..2_592_000 => format!("{} d ago", past / 86_400),
            _ => day_of(then),
        })
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The day of `seconds` since 1970, in UTC, such as "2 Dec 2026".
fn day_of(seconds: i64) -> String {
    let (year, month, day) = civil_of(seconds.div_euclid(86_400));
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// The year, month and day of `days` since 1970 (Howard Hinnant's algorithm).
fn civil_of(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The days since 1970 of a day.
fn days_of(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An ISO 8601 time, such as `2026-12-08T18:00:00.000Z` or with an offset, in seconds since 1970.
fn seconds_of(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let rest = text.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let hours = rest.get(1..3)?.parse::<i64>().ok()?;
            let minutes = rest.get(rest.len() - 2..)?.parse::<i64>().ok()?;
            sign * (hours * 3600 + minutes * 60)
        }
    };
    Some(days_of(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// What the agent offers for earlier conversations.
#[derive(Debug, Clone, Copy, Default)]
struct Offers {
    list: bool,
    load: bool,
    resume: bool,
}

/// One conversation.
#[derive(Debug)]
pub struct Conversation {
    setup: Setup,
    /// The other MCP servers the open session started with, which it keeps while Settings change.
    servers: Vec<McpServer>,
    /// The chat has said that those in Settings changed since.
    servers_changed: bool,
    /// Every environment value an MCP server was given, for `without_values`.
    values: Vec<String>,
    /// The name the agent goes by, given to the `crabsim-mcp` it starts (ADR 0033): set for an
    /// agent crabsim started, so it is the name in the agent's `CRABSIM_AGENT`.
    agent_name: Option<String>,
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
    /// Each prompt's message, by its place in `entries`.
    prompted: HashMap<u64, usize>,
    /// The tool calls the agent asked a permission for, by id.
    carded: HashSet<String>,
    /// The mode crabsim last said ran a change of its own without a card, if it said so.
    skipping: Option<Option<String>>,
    /// The prompt asking the agent for its own breakdown of its context, while it runs, and the
    /// breakdown it gave, shown in the Context section rather than the conversation.
    breakdown_prompt: Option<u64>,
    breakdown: Option<String>,
    queued: Vec<String>,
    /// What goes with the messages kept for the end of a turn: the latest's.
    queued_attached: Attached,
    note_sent: bool,
    cancelling: bool,
    /// crabsim's changing operations the user allowed for this conversation.
    allowed: HashSet<String>,
    /// The model files the agent's calls of crabsim's operations named, in the order first named.
    files: Vec<String>,
    /// Files the agent claimed, whose claim the window hasn't looked at yet.
    claims: Vec<String>,
    /// The claim calls already noted, by id.
    claim_calls: HashSet<String>,
    /// The waits for an answer already noted, by id.
    wait_calls: HashSet<String>,
    /// The requests the agent's own changes named, by file: they tell the name its requests give
    /// it, even when it released its claim before the window looked.
    marks: Vec<(String, Mark)>,
    /// The calls naming the agent's requests already noted, by id.
    edit_calls: HashSet<String>,
    /// The names the agent's requests give it, learnt from its claims.
    agents: Vec<String>,
    /// The requests are to be read again: a turn ended, a wait began or a card was answered.
    reading: bool,
    /// The user's answers the agent wasn't given are to be asked for.
    delivery: bool,
    /// crabsim's messages kept until the agent's turn ends.
    told: Vec<String>,
    /// The logins the agent offers.
    logins: Vec<Login>,
    /// The login card whose login runs, by its place in `entries`.
    logging_in: Option<usize>,
    /// What the agent offers for earlier conversations (spec issue 174, PR 5).
    offers: Offers,
    /// The earlier conversations listed so far, the open one among them, and the cursor of the
    /// next page if the agent has one.
    earlier: Vec<Earlier>,
    cursor: Option<String>,
    /// An earlier conversation is being opened.
    opening: bool,
    /// The conversation has shown nothing of the user's or the agent's: a new one.
    fresh: bool,
    /// Counts the conversations shown, so the window forgets what it kept of the last.
    generation: u64,
    /// The message the last replayed user's words came in, and what went with it.
    replayed: Option<String>,
    replayed_attached: Attached,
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
            entries: vec![Entry::Note(setup.project.note())],
            setup,
            servers: Vec::new(),
            servers_changed: false,
            values: Vec::new(),
            agent_name: None,
            next_id: 1,
            asked: HashMap::new(),
            outbox: Vec::new(),
            phase: Phase::Starting,
            session: None,
            header: Header::default(),
            tools: HashMap::new(),
            prompts: HashSet::new(),
            prompted: HashMap::new(),
            carded: HashSet::new(),
            skipping: None,
            breakdown_prompt: None,
            breakdown: None,
            queued: Vec::new(),
            queued_attached: Attached::default(),
            note_sent: false,
            cancelling: false,
            allowed: HashSet::new(),
            files: Vec::new(),
            claims: Vec::new(),
            claim_calls: HashSet::new(),
            wait_calls: HashSet::new(),
            marks: Vec::new(),
            edit_calls: HashSet::new(),
            agents: Vec::new(),
            reading: false,
            delivery: false,
            told: Vec::new(),
            logins: Vec::new(),
            logging_in: None,
            offers: Offers::default(),
            earlier: Vec::new(),
            cursor: None,
            opening: false,
            fresh: true,
            generation: 0,
            replayed: None,
            replayed_attached: Attached::default(),
        };
        conversation.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                // `_meta["terminal-auth"]` says crabsim also runs a login offered the older way.
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false, "auth": { "terminal": true }, "_meta": { "terminal-auth": true } },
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

    /// Sends the user's message: a turn of its own while the agent waits, and otherwise kept by
    /// crabsim, where the user can take it back: until the agent starts its next tool call, then
    /// into its running turn, where it steers, and else until its turn ends. A message handed to
    /// the agent can't be taken back alone, only by stopping its whole turn, as ACP has no way to
    /// withdraw one prompt (Marcus, 2026-12-14).
    pub fn send(&mut self, text: &str) -> Sent {
        self.send_attached(text, &Attached::default())
    }

    /// Sends the user's message as `send` does, with the open model and the selection `attached`,
    /// told the agent in a block of crabsim's own before the user's words.
    pub fn send_attached(&mut self, text: &str, attached: &Attached) -> Sent {
        let text = text.trim();
        if text.is_empty() || matches!(self.phase, Phase::Ended(_)) {
            return Sent::Not;
        }
        match self.phase {
            Phase::Ready => {
                self.prompt(text.to_string(), false, attached.clone());
                Sent::Prompted
            }
            _ => {
                self.queued.push(text.to_string());
                if !attached.is_empty() {
                    self.queued_attached = attached.clone();
                }
                Sent::Queued
            }
        }
    }

    fn prompt(&mut self, text: String, steered: bool, attached: Attached) {
        // An agent reads its own command only at the very start of what it is sent: Copilot 1.0.117,
        // sent `/model` after crabsim's note on 2026-12-01, answered it as a message. So a command
        // goes alone, and the note and what was attached wait for the next message.
        let attached = if is_command(&text) { Attached::default() } else { attached };
        let said = attached.said();
        self.prompt_as(text.clone(), said, Entry::User { text, steered, attached, waits: steered });
    }

    /// Sends `text` as a turn, or into the running one, after `said` if given, shown as `entry`;
    /// crabsim's note goes with the first message that isn't the agent's command.
    fn prompt_as(&mut self, text: String, said: Option<String>, entry: Entry) {
        let Some(session) = self.session.clone() else { return };
        let mut blocks = Vec::new();
        if !self.note_sent && !is_command(&text) {
            blocks.push(json!({ "type": "text", "text": self.note() }));
            self.note_sent = true;
        }
        if let Some(said) = said {
            blocks.push(json!({ "type": "text", "text": said }));
        }
        blocks.push(json!({ "type": "text", "text": text }));
        self.entries.push(entry);
        self.fresh = false;
        let id = self.request("session/prompt", json!({ "sessionId": session, "prompt": blocks }), Asked::Prompt);
        self.prompts.insert(id);
        self.prompted.insert(id, self.entries.len() - 1);
        self.phase = Phase::Working;
    }

    /// Whether the messages kept go into the agent's running turn at its next step, rather than
    /// waiting for the turn to end.
    pub fn steers_at_next_step(&self) -> bool {
        self.phase == Phase::Working && self.header.steers && !self.cancelling
    }

    /// Takes back the message kept at `at` in `queued`, which the agent hasn't been sent, giving
    /// its text. None when there is no such message.
    pub fn withdraw(&mut self, at: usize) -> Option<String> {
        if at >= self.queued.len() {
            return None;
        }
        let text = self.queued.remove(at);
        if self.queued.is_empty() {
            self.queued_attached = Attached::default();
        }
        Some(text)
    }

    /// The agent began a step, a tool call: the messages kept go into its running turn now, where
    /// it steers, and it takes them in once the step ends.
    fn steer_queued(&mut self) {
        if !self.steers_at_next_step() || self.opening || self.queued.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.queued).join("\n\n");
        let attached = std::mem::take(&mut self.queued_attached);
        self.prompt(text, true, attached);
    }

    /// Stops the agent's turn, Stop or Esc: the agent is told, its open permission prompts are
    /// answered as cancelled, and the messages waiting for its turn to end are given back, joined,
    /// for the user to send again or not.
    pub fn cancel(&mut self) -> String {
        let back = std::mem::take(&mut self.queued).join("\n\n");
        self.queued_attached = Attached::default();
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

    /// The name the agent goes by, which the `crabsim-mcp` it starts is told with `--agent`, so it
    /// is the agent its shell's CLI acts as (ADR 0033).
    /// Its requests go by that name too, so the agent is known as theirs from the start, however
    /// it makes them: through crabsim's MCP server or the CLI in its shell, with or without a claim
    /// the window sees.
    pub fn set_agent_name(&mut self, name: &str) {
        self.agent_name = Some(name.to_string());
        self.learn_agent(name);
    }

    /// crabsim's note as the agent is sent it with the user's first message: the project's (`Project::note`), for an agent
    /// crabsim started where its drafts folder is (spec issue 251), and the first message when the
    /// agent's system prompt doesn't take it (ADR 0035).
    pub fn note(&self) -> String {
        let mut note = self.setup.project.note();
        if let Some(name) = &self.agent_name {
            note += &format!(" Your drafts folder is {}. The `crabsim` CLI in your shell acts as you.", self.setup.project.drafts(name).display());
        }
        if !self.header.appends && !self.setup.first_message.is_empty() {
            note += "\n\n";
            note += &self.setup.first_message;
        }
        note
    }

    /// What a session is opened with beside its folder and MCP server: the first message appended
    /// to the agent's own system prompt, where it takes that.
    fn session_params(&self, mut params: Value) -> Value {
        if self.header.appends && !self.setup.first_message.is_empty() {
            params["systemPrompt"] = json!({ "mode": "append", "content": [{ "type": "text", "text": self.setup.first_message }] });
        }
        if let (true, Some(tools)) = (self.header.chooses_tools, self.builtin_tools()) {
            let mut tools = tools.to_vec();
            for plumbing in CLAUDE_PLUMBING {
                if !tools.iter().any(|tool| tool == plumbing) {
                    tools.push(plumbing.to_string());
                }
            }
            params["_meta"]["claudeCode"]["options"]["tools"] = json!(tools);
        }
        // The tools of other MCP servers that agents don't get, as far as crabsim knows them, so
        // the agent never sees them; any other is refused as it is asked for.
        let left_out: Vec<String> = self.other_servers().iter().flat_map(permissions::left_out).collect();
        if self.header.chooses_tools && !left_out.is_empty() {
            params["_meta"]["claudeCode"]["options"]["disallowedTools"] = json!(left_out);
        }
        params
    }

    /// The built-in tools the profile gives the agent, if it names them.
    fn builtin_tools(&self) -> Option<&[String]> {
        self.setup.profile.as_ref().and_then(|profile| profile.builtin_tools.as_deref())
    }

    /// The `crabsim-mcp` the agent starts, as `session/new` gives it, on the profile chosen.
    pub fn mcp_server(&self) -> Value {
        let mut args: Vec<Value> = self.setup.project.arguments().into_iter().map(Value::String).collect();
        if let Some(name) = &self.agent_name {
            args.extend([json!("--agent"), json!(name)]);
        }
        if let Some(profile) = self.setup.profile.as_ref().filter(|profile| profile.name != crabsim_catalogue::DEFAULT_PROFILE) {
            args.extend([json!("--profile"), json!(profile.name)]);
        }
        json!({ "name": "crabsim", "command": self.setup.mcp.display().to_string(), "args": args, "env": [] })
    }

    /// Every MCP server the agent starts: crabsim's, then the profile's others.
    pub fn mcp_servers(&self) -> Value {
        Value::Array(std::iter::once(self.mcp_server()).chain(self.other_servers().iter().map(McpServer::to_acp)).collect())
    }

    /// The MCP servers beside crabsim's that the next session starts with.
    fn other_servers(&self) -> &[McpServer] {
        self.setup.profile.as_ref().map_or(&[], |profile| &profile.mcp_servers)
    }

    /// The MCP servers beside crabsim's as they are now (spec issue 417): the next session,
    /// another conversation's, starts with them. The open one keeps those it has, and says so
    /// once when they differ.
    pub fn set_other_servers(&mut self, servers: Vec<McpServer>) {
        let profile = self.setup.profile.get_or_insert_with(crabsim_catalogue::Profile::crabsims);
        profile.mcp_servers = servers;
        let given = |servers: &[McpServer]| servers.iter().map(|server| McpServer { known: Vec::new(), ..server.clone() }).collect::<Vec<_>>();
        let differ = given(self.other_servers()) != given(&self.servers);
        let open = self.session.is_some() && !matches!(self.phase, Phase::Ended(_));
        if differ && open && !self.servers_changed {
            self.servers_changed = true;
            self.info(SERVERS_CHANGED);
        }
    }

    /// The session about to open starts with the MCP servers as they are now.
    fn start_servers(&mut self) {
        self.servers = self.other_servers().to_vec();
        self.servers_changed = false;
        let values: Vec<String> = self.servers.iter().flat_map(|server| server.env.iter().map(|(_, value)| value.clone())).filter(|value| !value.is_empty()).collect();
        for value in values {
            if !self.values.contains(&value) {
                self.values.push(value);
            }
        }
    }

    /// A line to or from the agent as a recording may keep it: without the environment values its
    /// MCP servers were given, which can hold a password or key. Those crabsim gives go whatever
    /// they are, as `*`, which a replay takes for anything; elsewhere, such as in what the agent
    /// says of a server, all but the shortest do (`crabsim_catalogue::hide_values`).
    pub fn without_values(&self, line: &str) -> String {
        if self.values.is_empty() {
            return line.to_string();
        }
        let hide = |text: &str| crabsim_catalogue::hide_values(text, self.values.iter().map(String::as_str));
        let Ok(mut message) = serde_json::from_str::<Value>(line) else { return hide(line) };
        for server in message["params"]["mcpServers"].as_array_mut().into_iter().flatten() {
            for variable in server["env"].as_array_mut().into_iter().flatten() {
                variable["value"] = json!("*");
            }
        }
        fn each(value: &mut Value, hide: &dyn Fn(&str) -> String) {
            match value {
                Value::String(text) => *text = hide(text),
                Value::Array(items) => items.iter_mut().for_each(|item| each(item, hide)),
                Value::Object(fields) => fields.values_mut().for_each(|field| each(field, hide)),
                _ => {}
            }
        }
        each(&mut message, &hide);
        message.to_string()
    }

    /// What the agent works on.
    pub fn project(&self) -> &Project {
        &self.setup.project
    }

    fn working_directory(&self) -> String {
        self.setup.project.working_directory().display().to_string()
    }

    // Logins (spec issue 174, PR 3).

    /// Asks the agent for a session in the project's working directory, with `crabsim-mcp` on it.
    fn open_session(&mut self) {
        self.start_servers();
        let servers = self.mcp_servers();
        let params = self.session_params(json!({ "cwd": self.working_directory(), "mcpServers": servers }));
        self.request("session/new", params, Asked::NewSession);
        self.phase = Phase::Starting;
    }

    /// Shows the agent's logins on a card: for its session, which opens once the user logged in,
    /// or for a message, which the user sends again.
    fn offer_logins(&mut self, why: String, for_session: bool) {
        self.entries.push(Entry::Login(LoginCard { why, methods: self.logins.clone(), state: LoginState::Waiting, opens_session: for_session }));
        if for_session {
            self.phase = Phase::LoggingIn;
        }
    }

    /// Starts the login `id` on the card at `at`: the login to run in a window of its own, or none
    /// when the agent runs it itself, asked through `authenticate`.
    pub fn log_in(&mut self, at: usize, id: &str) -> Result<Option<TerminalLogin>, String> {
        let Some(Entry::Login(card)) = self.entries.get_mut(at) else { return Err("There's no login card there.".to_string()) };
        if matches!(card.state, LoginState::Running(_) | LoginState::Done) {
            return Err("A login runs already.".to_string());
        }
        let method = card.methods.iter().find(|method| method.id == id).cloned().ok_or_else(|| format!("The agent offers no login {id}."))?;
        let run = match method.kind {
            LoginKind::Terminal(login) => Some(login),
            LoginKind::Agent => None,
            LoginKind::Unknown(kind) => return Err(format!("crabsim can't run a login of the kind {kind}.")),
        };
        card.state = LoginState::Running(method.name);
        self.logging_in = Some(at);
        if run.is_none() {
            self.request("authenticate", json!({ "methodId": id }), Asked::Authenticate);
        }
        Ok(run)
    }

    /// crabsim couldn't open a window for the login, so the card shows `line` for the user to run
    /// in a terminal, saying `why`; `login_ended` once the user says it's done.
    pub fn login_shown(&mut self, line: String, why: String) {
        if let Some(Entry::Login(card)) = self.logging_in.and_then(|at| self.entries.get_mut(at)) {
            card.state = LoginState::ToRun { line, why };
        }
    }

    /// The login running ended: logged in, the session is asked for again, or the user sends
    /// their message again; otherwise the card says why, offering the logins again.
    pub fn login_ended(&mut self, outcome: Result<(), String>) {
        let Some(at) = self.logging_in.take() else { return };
        let Some(Entry::Login(card)) = self.entries.get_mut(at) else { return };
        match outcome {
            Ok(()) => {
                card.state = LoginState::Done;
                if card.opens_session {
                    self.open_session();
                } else {
                    self.info("Logged in. Send your message again.");
                }
            }
            Err(why) => card.state = LoginState::Failed(why),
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
        for prompt in std::mem::take(&mut self.prompts) {
            self.taken_in(prompt);
        }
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
                Asked::NewSession if error["code"] == AUTH_REQUIRED && !self.logins.is_empty() => self.offer_logins(said, true),
                Asked::NewSession => self.ended(format!("The agent couldn't open a session: {said}. If it needs a login, log in through the agent's own login first, then open the chat again.")),
                Asked::Authenticate => self.login_ended(Err(format!("The agent refused the login: {said}"))),
                Asked::Prompt => {
                    self.info(format!("The agent refused the message: {said}"));
                    if error["code"] == AUTH_REQUIRED && !self.logins.is_empty() {
                        self.offer_logins(said, false);
                    }
                    self.turn_ended(id);
                }
                Asked::Load { earlier } | Asked::Resume { earlier } => {
                    self.opening = false;
                    self.replayed = None;
                    self.reset();
                    self.info(format!("The agent couldn't open “{}”: {}. This is a new conversation.", earlier.name(), said.trim_end_matches('.')));
                    self.open_session();
                }
                Asked::List { .. } => {}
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
                self.header.appends =
                    result["agentCapabilities"]["sessionCapabilities"]["systemPrompt"]["mode"]["append"].is_object() || APPENDING_AGENTS.iter().any(|known| named(known));
                self.header.chooses_tools = TOOL_CHOOSING_AGENTS.iter().any(|known| named(known));
                if self.builtin_tools().is_some() && !self.header.chooses_tools {
                    self.info(TOOLS_NOT_CHOSEN);
                }
                if result["protocolVersion"].as_u64().is_some_and(|version| version != PROTOCOL_VERSION) {
                    self.info(format!("The agent speaks protocol version {}; crabsim speaks {PROTOCOL_VERSION}", result["protocolVersion"]));
                }
                self.logins = result["authMethods"].as_array().map(|methods| methods.iter().filter_map(Login::read).collect()).unwrap_or_default();
                let capabilities = &result["agentCapabilities"];
                let session = &capabilities["sessionCapabilities"];
                self.offers = Offers { list: session["list"].is_object(), load: capabilities["loadSession"] == true, resume: session["resume"].is_object() };
                self.open_session();
            }
            Asked::Authenticate => self.login_ended(Ok(())),
            Asked::NewSession => {
                self.session = result["sessionId"].as_str().map(str::to_string);
                self.opened(result);
            }
            Asked::Load { earlier } | Asked::Resume { earlier } => {
                self.opening = false;
                self.replayed = None;
                self.session = Some(earlier.id.clone());
                if self.header.title.is_none() {
                    self.header.title = Some(earlier.name());
                }
                if !self.offers.load {
                    self.info(format!("Carrying on “{}”: the agent remembers it, and the chat shows what follows", earlier.name()));
                }
                // Its requests are read for their cards, as at the end of a turn.
                self.reading = true;
                self.opened(result);
            }
            Asked::List { more } => {
                let found = result["sessions"].as_array().into_iter().flatten().filter_map(|session| {
                    Some(Earlier { id: session["sessionId"].as_str()?.to_string(), title: session["title"].as_str().map(str::to_string), updated_at: session["updatedAt"].as_str().map(str::to_string) })
                });
                if !more {
                    self.earlier.clear();
                }
                self.earlier.extend(found);
                self.cursor = result["nextCursor"].as_str().map(str::to_string);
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

    /// A session opened, new or earlier: the agent's modes and settings as it gives them, then the
    /// earlier conversations listed again and what waited for it sent.
    fn opened(&mut self, result: &Value) {
        if result["modes"].is_object() {
            self.header.modes = items(&result["modes"]["availableModes"], "id");
            self.header.mode = result["modes"]["currentModeId"].as_str().map(str::to_string);
        }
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
        self.list_earlier(false);
        self.send_queued();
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
        if self.breakdown_prompt == Some(prompt) {
            self.breakdown_prompt = None;
            if self.breakdown.is_none() {
                self.breakdown = Some("The agent gave no breakdown.".to_string());
            }
        }
        // A prompt answered while later ones wait means the agent takes in the next, as Claude's
        // adapter does a message sent during its turn (spec issue 174, PR 6, #233).
        self.taken_in(prompt);
        if let Some(&next) = self.prompts.iter().min() {
            self.taken_in(next);
        }
        if self.prompts.is_empty() && self.phase == Phase::Working {
            self.phase = Phase::Ready;
            self.cancelling = false;
            self.reading = true;
            self.delivery = true;
            // Its title may have changed, and when it was last active has.
            self.list_earlier(false);
            self.send_queued();
        }
    }

    /// The agent took in the message of `prompt`, or ended it: it no longer waits.
    fn taken_in(&mut self, prompt: u64) {
        if let Some(Entry::User { waits, .. }) = self.prompted.get(&prompt).copied().and_then(|at| self.entries.get_mut(at)) {
            *waits = false;
        }
    }

    /// The messages kept for the end of a turn go as one turn: the user's first, then crabsim's.
    fn send_queued(&mut self) {
        if self.phase != Phase::Ready {
            return;
        }
        if !self.queued.is_empty() {
            let text = std::mem::take(&mut self.queued).join("\n\n");
            let attached = std::mem::take(&mut self.queued_attached);
            self.prompt(text, false, attached);
        } else if !self.told.is_empty() {
            let text = std::mem::take(&mut self.told).join("\n\n");
            self.prompt_as(text.clone(), None, Entry::Crabsim(text));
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
        if let Some(id) = &tool_call {
            self.carded.insert(id.clone());
            self.tool_update(call);
        }
        let known = tool_call.as_deref().and_then(|id| self.tool(id)).cloned();
        let whose = known.as_ref().map_or_else(|| permissions::whose(call, &self.setup.operations), |known| known.whose.clone());
        let input = if call["rawInput"].is_null() { known.as_ref().map_or(Value::Null, |known| known.input.clone()) } else { call["rawInput"].clone() };
        let options = AgentOption::list(params);
        // A tool of another MCP server that agents don't get: refused, saying why.
        let outside = match &whose {
            Whose::Agent => permissions::outside_profile(call, &self.servers),
            Whose::Crabsim { .. } => None,
        };
        if let Some(why) = outside {
            let outcome = match option_of(&options, "reject_once") {
                Some(reject) => json!({ "outcome": "selected", "optionId": reject.id }),
                None => json!({ "outcome": "cancelled" }),
            };
            self.reply(id, json!({ "outcome": outcome }));
            if let Some(Entry::Tool(call)) = tool_call.and_then(|call| self.tools.get(&call).copied()).and_then(|at| self.entries.get_mut(at)) {
                call.note = Some(why);
            }
            return;
        }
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
            "tool_call" | "tool_call_update" => {
                let began = update["toolCallId"].as_str().is_none_or(|id| !self.tools.contains_key(id));
                self.tool_update(update);
                if began {
                    self.steer_queued();
                }
            }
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
                self.header.commands = update["availableCommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|command| SlashCommand {
                        name: text_of(&command["name"]),
                        description: text_of(&command["description"]),
                        hint: command["input"]["hint"].as_str().filter(|hint| !hint.is_empty()).map(str::to_string),
                    })
                    .collect();
            }
            "current_mode_update" => self.header.mode = update["currentModeId"].as_str().map(str::to_string),
            "config_option_update" => self.read_settings(&update["configOptions"]),
            "session_info_update" => {
                if let Some(title) = update["title"].as_str() {
                    self.header.title = Some(title.to_string());
                    let open = self.session.clone();
                    if let Some(earlier) = self.earlier.iter_mut().find(|earlier| Some(&earlier.id) == open.as_ref()) {
                        earlier.title = Some(title.to_string());
                    }
                }
            }
            // The user's own messages come back only while an earlier conversation is loaded.
            "user_message_chunk" if self.opening => self.user_chunk(update),
            "usage_update" => {
                let cost = update["cost"]["amount"].as_f64().map(|amount| format!("{amount:.2} {}", update["cost"]["currency"].as_str().unwrap_or_default()).trim().to_string());
                self.header.context = Some(Context { used: update["used"].as_u64().unwrap_or(0), size: update["size"].as_u64().unwrap_or(0), cost });
            }
            // What this client doesn't show.
            _ => {}
        }
    }

    fn chunk(&mut self, thought: bool, update: &Value) {
        let text = block_text(&update["content"]);
        // The agent's answer to crabsim asking for its breakdown goes to the Context section.
        if self.breakdown_prompt.is_some() {
            if !thought {
                self.breakdown.get_or_insert_with(String::new).push_str(&text);
            }
            return;
        }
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
                self.tools.insert(id.clone(), self.entries.len() - 1);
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
        let Whose::Crabsim { operation, read_only } = call.whose.clone() else {
            // The agent's shell running crabsim's CLI, which acts as the agent (ADR 0033), names
            // the files it works on as crabsim's operations do: the agent made its requests in
            // them, through `crabsim call` (Marcus's test of 2026-12-14).
            if let Some(command) = call.input["command"].as_str().filter(|command| crate::measure::runs_crabsim(command)) {
                for path in paths_in(command) {
                    self.note_file(path);
                }
            }
            return;
        };
        let (status, input, line) = (call.status, call.input.clone(), call.line());
        self.noted(&id, &operation, status, &input);
        // A change of crabsim's done with no card: the agent's own mode skipped asking, which crabsim
        // says once, and again after the mode changes (spec issue 174, PR 6). Not while a loaded
        // conversation replays, whose cards aren't sent again.
        if status == ToolStatus::Completed && !read_only && !self.opening && !self.carded.contains(&id) && self.skipping.as_ref() != Some(&self.header.mode) {
            self.skipping = Some(self.header.mode.clone());
            let mode = self.header.mode.as_ref().map(|mode| self.header.modes.iter().find(|known| &known.value == mode).map_or_else(|| mode.clone(), |known| known.name.clone()));
            let who = mode.map_or_else(|| "The agent".to_string(), |mode| format!("The agent's mode {mode}"));
            self.info(format!("{who} ran a change of crabsim's without asking you: {line}. crabsim's changes stay guarded by claims, agreement and undo."));
        }
    }

    /// Notes a model file the agent works on, whose requests are read for it.
    fn note_file(&mut self, path: String) {
        if !self.files.contains(&path) {
            self.files.push(path);
        }
    }

    /// Notes what a call of crabsim's operation says about the agent's requests: the files it
    /// works on, a claim whose holder tells the agent's name, and a wait for the user's answer,
    /// while which its cards should show.
    fn noted(&mut self, id: &str, operation: &str, status: ToolStatus, input: &Value) {
        let Some(path) = input["path"].as_str().map(str::to_string) else { return };
        self.note_file(path.clone());
        match operation {
            "claim_model" if status == ToolStatus::Completed && self.claim_calls.insert(id.to_string()) => self.claims.push(path),
            "wait_for_answer" if self.wait_calls.insert(id.to_string()) => self.reading = true,
            // edit_model's batches in conversations recorded before the change operations
            // (spec issue 353, PR E4), and those operations.
            "edit_model" | "add_request" | "revise_request" | "withdraw_request" | "add_draft" | "set_draft" | "remove_draft" if status == ToolStatus::Completed && self.edit_calls.insert(id.to_string()) => {
                let marks: Vec<Mark> = match operation {
                    "edit_model" => input["changes"].as_array().into_iter().flatten().filter_map(Mark::of).collect(),
                    operation => Mark::named(operation, input).into_iter().collect(),
                };
                if !marks.is_empty() {
                    self.marks.extend(marks.into_iter().map(|mark| (path.clone(), mark)));
                    self.reading = true;
                }
            }
            _ => {}
        }
    }
}

/// The model files a shell command names as an operation's `"path"`, such as `crabsim call
/// edit_model --models m '{"path":"line.json","changes":[...]}'`.
fn paths_in(command: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut rest = command;
    while let Some(at) = rest.find("\"path\"") {
        rest = &rest[at + "\"path\"".len()..];
        let Some(value) = rest.trim_start().strip_prefix(':').map(str::trim_start).and_then(|value| value.strip_prefix('"')) else { continue };
        let Some(end) = value.find('"') else { break };
        let path = &value[..end];
        if !path.is_empty() && !paths.iter().any(|known| known == path) {
            paths.push(path.to_string());
        }
        rest = &value[end..];
    }
    paths
}

/// A part of what fills the agent's context, for the Context section (spec issue 174, PR 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPart {
    pub kind: ContextKind,
    pub tokens: u64,
    /// Worked out by crabsim, about four bytes a token, rather than said by the agent.
    pub estimated: bool,
}

/// What a part of the context is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContextKind {
    /// crabsim's tools and instructions, as `crabsim-mcp` offers them.
    CrabsimTools,
    /// What crabsim's operations gave the agent, and what it sent them.
    CrabsimResults,
    /// The agent's own tools' calls and results.
    AgentTools,
    /// The user's messages, crabsim's note and crabsim's own turns.
    Messages,
    /// The agent's messages and thinking.
    Replies,
    /// The rest of what the agent says it uses: its own system prompt, tools and memory.
    AgentSetup,
}

impl ContextKind {
    pub fn name(self) -> &'static str {
        match self {
            ContextKind::CrabsimTools => "crabsim's tools",
            ContextKind::CrabsimResults => "crabsim's results",
            ContextKind::AgentTools => "the agent's own tools",
            ContextKind::Messages => "your messages",
            ContextKind::Replies => "the agent's replies",
            ContextKind::AgentSetup => "the agent's own setup",
        }
    }
}

/// About four bytes a token, as for English text and JSON.
pub fn tokens_of(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

/// The Context section (spec issue 174, PR 6): what fills the agent's context, worked out live
/// from what passes through the chat, and the agent's own breakdown when asked for.
impl Conversation {
    /// The parts of the agent's context, largest first among those crabsim sees, the agent's
    /// own setup last, as the rest of what the agent says it uses: `tool_list` is the size in
    /// bytes of crabsim's tool list and instructions.
    pub fn context_parts(&self, tool_list: usize) -> Vec<ContextPart> {
        let mut bytes: Vec<(ContextKind, usize)> = vec![(ContextKind::CrabsimTools, tool_list), (ContextKind::CrabsimResults, 0), (ContextKind::AgentTools, 0), (ContextKind::Messages, 0), (ContextKind::Replies, 0)];
        let mut add = |kind: ContextKind, more: usize| {
            if let Some((_, so_far)) = bytes.iter_mut().find(|(known, _)| *known == kind) {
                *so_far += more;
            }
        };
        for entry in &self.entries {
            match entry {
                Entry::Note(text) | Entry::Crabsim(text) => add(ContextKind::Messages, text.len()),
                Entry::User { text, attached, .. } => add(ContextKind::Messages, text.len() + attached.said().map_or(0, |said| said.len())),
                Entry::Agent { text, .. } | Entry::Thought { text, .. } => add(ContextKind::Replies, text.len()),
                Entry::Tool(call) => {
                    let size = call.content.iter().map(String::len).sum::<usize>() + if call.input.is_null() { 0 } else { call.input.to_string().len() } + if call.output.is_null() { 0 } else { call.output.to_string().len() };
                    let kind = if matches!(call.whose, Whose::Crabsim { .. }) { ContextKind::CrabsimResults } else { ContextKind::AgentTools };
                    add(kind, size);
                }
                _ => {}
            }
        }
        let mut parts: Vec<ContextPart> = bytes.into_iter().map(|(kind, bytes)| ContextPart { kind, tokens: tokens_of(bytes), estimated: true }).collect();
        if let Some(context) = &self.header.context {
            let seen: u64 = parts.iter().map(|part| part.tokens).sum();
            parts.push(ContextPart { kind: ContextKind::AgentSetup, tokens: context.used.saturating_sub(seen), estimated: true });
        }
        parts
    }

    /// Whether the agent can be asked for its own breakdown now: it offers `/context`, as Claude
    /// Code does, and waits for the user.
    pub fn can_ask_breakdown(&self) -> bool {
        self.phase == Phase::Ready && self.breakdown_prompt.is_none() && self.header.commands.iter().any(|command| command.name == "context")
    }

    /// Asks the agent for its own breakdown of its context, through its `/context`, between turns:
    /// its answer goes to the Context section, not the conversation.
    pub fn ask_breakdown(&mut self) -> Result<(), String> {
        if !self.can_ask_breakdown() {
            return Err("The agent gives its breakdown only between turns, if it offers /context".to_string());
        }
        let Some(session) = self.session.clone() else { return Err("The agent has no session yet".to_string()) };
        let id = self.request("session/prompt", json!({ "sessionId": session, "prompt": [{ "type": "text", "text": "/context" }] }), Asked::Prompt);
        self.prompts.insert(id);
        self.breakdown_prompt = Some(id);
        self.breakdown = None;
        self.phase = Phase::Working;
        Ok(())
    }

    /// The agent's own breakdown, as it last gave it, in its markdown.
    pub fn breakdown(&self) -> Option<&str> {
        self.breakdown.as_deref()
    }

    /// The agent is giving its breakdown.
    pub fn breakdown_asked(&self) -> bool {
        self.breakdown_prompt.is_some()
    }
}

/// Earlier conversations (spec issue 174, PR 5): listed from the agent's own, newest first, and
/// opened again, loaded with their history where the agent replays it, and otherwise resumed.
impl Conversation {
    /// Whether the agent lists earlier conversations and can open one.
    pub fn lists_earlier(&self) -> bool {
        self.offers.list && (self.offers.load || self.offers.resume)
    }

    /// The earlier conversations listed so far, newest first, without the open one.
    pub fn earlier(&self) -> Vec<&Earlier> {
        self.earlier.iter().filter(|earlier| Some(&earlier.id) != self.session.as_ref()).collect()
    }

    /// Whether the agent has more earlier conversations than listed.
    pub fn more_earlier(&self) -> bool {
        self.cursor.is_some()
    }

    /// Lists the next page of earlier conversations.
    pub fn list_more(&mut self) {
        self.list_earlier(true);
    }

    fn list_earlier(&mut self, more: bool) {
        if !self.lists_earlier() {
            return;
        }
        let mut params = json!({ "cwd": self.working_directory() });
        if more {
            let Some(cursor) = self.cursor.clone() else { return };
            params["cursor"] = json!(cursor);
        }
        self.request("session/list", params, Asked::List { more });
    }

    /// The latest earlier conversation, offered to carry on while this one is new.
    pub fn carry_on(&self) -> Option<&Earlier> {
        if !self.fresh || self.phase != Phase::Ready {
            return None;
        }
        self.earlier().into_iter().next()
    }

    /// Whether another conversation may be opened now: not while the agent works or one opens.
    pub fn can_switch(&self) -> bool {
        self.phase == Phase::Ready && !self.opening
    }

    /// An earlier conversation is being opened.
    pub fn loading(&self) -> bool {
        self.opening
    }

    /// Counts the conversations shown: it changes as another opens, so the window forgets what it
    /// kept by an entry's place, such as a comment typed on a card.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn switching(&self) -> Result<(), String> {
        if self.can_switch() { Ok(()) } else { Err("Wait for the agent's turn to end, or stop it".to_string()) }
    }

    /// Opens the earlier conversation `id`, as it was: its history replayed where the agent does
    /// that, and otherwise carried on from here.
    pub fn open_earlier(&mut self, id: &str) -> Result<(), String> {
        if !self.lists_earlier() {
            return Err("The agent can't open earlier conversations".to_string());
        }
        self.switching()?;
        let earlier = self.earlier.iter().find(|earlier| earlier.id == id).cloned().ok_or_else(|| format!("There's no conversation {id}"))?;
        self.reset();
        self.note_sent = true;
        self.fresh = false;
        self.opening = true;
        self.header.title = Some(earlier.name());
        self.start_servers();
        let params = self.session_params(json!({ "sessionId": earlier.id, "cwd": self.working_directory(), "mcpServers": self.mcp_servers() }));
        if self.offers.load {
            self.request("session/load", params, Asked::Load { earlier });
        } else {
            self.request("session/resume", params, Asked::Resume { earlier });
        }
        self.phase = Phase::Starting;
        Ok(())
    }

    /// Starts a new conversation with the same agent.
    pub fn new_conversation(&mut self) -> Result<(), String> {
        self.switching()?;
        self.reset();
        self.open_session();
        Ok(())
    }

    /// Forgets what the conversation showed, for another.
    fn reset(&mut self) {
        self.entries = vec![Entry::Note(self.setup.project.note())];
        self.tools.clear();
        self.prompts.clear();
        self.prompted.clear();
        self.carded.clear();
        self.skipping = None;
        self.breakdown_prompt = None;
        self.breakdown = None;
        self.queued.clear();
        self.queued_attached = Attached::default();
        self.note_sent = false;
        self.cancelling = false;
        self.allowed.clear();
        self.told.clear();
        self.logging_in = None;
        self.session = None;
        self.header.title = None;
        self.header.context = None;
        self.fresh = true;
        self.generation += 1;
    }

    /// A text block of the user's from a conversation being loaded: crabsim's note is left out,
    /// what crabsim said went with it goes back to its chips, and crabsim's own messages show as
    /// crabsim's.
    fn user_chunk(&mut self, update: &Value) {
        let text = block_text(&update["content"]);
        let message = update["messageId"].as_str().map(str::to_string);
        let same = message.is_some() && message == self.replayed;
        if !same {
            self.replayed_attached = Attached::default();
        }
        self.replayed = message;
        // As it was sent, with the drafts folder and the first message, or without.
        let text = [self.note(), self.setup.project.note()].iter().find_map(|note| text.strip_prefix(note)).unwrap_or(&text).trim();
        if text.is_empty() || text.starts_with("[crabsim] You are in the chat inside crabsim's window") {
            return;
        }
        if let Some(attached) = Attached::read(text) {
            self.replayed_attached = attached;
            return;
        }
        if text.starts_with("[crabsim]") {
            match self.entries.last_mut() {
                Some(Entry::Crabsim(so_far)) if same => {
                    so_far.push_str("\n\n");
                    so_far.push_str(text);
                }
                _ => self.entries.push(Entry::Crabsim(text.to_string())),
            }
            return;
        }
        match self.entries.last_mut() {
            Some(Entry::User { text: so_far, .. }) if same => {
                so_far.push_str("\n\n");
                so_far.push_str(text);
            }
            _ => self.entries.push(Entry::User { text: text.to_string(), steered: false, attached: self.replayed_attached.clone(), waits: false }),
        }
    }
}

/// A request one of the agent's own calls named: of add_request and the others on requests and
/// their drafts, or a change of an `edit_model` batch recorded before them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mark {
    /// By its id, as revising one does.
    Id(String),
    /// A new request without an id, by what it says.
    Said { words: Option<String>, reason: Option<String> },
}

impl Mark {
    /// The request an `edit_model` batch's change names.
    fn of(change: &Value) -> Option<Mark> {
        Mark::named(change["change"].as_str()?, change)
    }

    /// The request the operation or change `kind` names with `fields`.
    fn named(kind: &str, fields: &Value) -> Option<Mark> {
        let text = |key: &str| fields[key].as_str().map(str::to_string);
        match kind {
            "add_request" => match text("id") {
                Some(id) => Some(Mark::Id(id)),
                None => Some(Mark::Said { words: text("words"), reason: text("reason") }),
            },
            "set_request" | "remove_request" | "revise_request" | "withdraw_request" => text("id").map(Mark::Id),
            "add_draft" | "set_draft" | "remove_draft" => text("request").map(Mark::Id),
            _ => None,
        }
    }

    /// It names `request`, as `get_status` gives it.
    fn names(&self, request: &Value) -> bool {
        match self {
            Mark::Id(id) => request["id"] == id.as_str(),
            Mark::Said { words, reason } => (words.is_some() || reason.is_some()) && request["words"].as_str() == words.as_deref() && request["reason"].as_str() == reason.as_deref(),
        }
    }
}

/// Requests as cards (spec issue 174, PR 2). The window reads what the catalogue says and gives
/// it here: who holds a file the agent claimed (`claims_to_read`, `learn_agent`), the requests of
/// the files it works on (`files`, `read_requests`, when `take_reading` says), and the answers it
/// wasn't given (`take_answers` for each file, when `ready_for_answers` and `take_delivery` say),
/// which `tell` sends as a turn of crabsim's own.
impl Conversation {
    /// The model files the agent's calls of crabsim's operations named, in the order first named.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// The files the agent claimed since last asked, whose holder tells the agent's name.
    pub fn claims_to_read(&mut self) -> Vec<String> {
        std::mem::take(&mut self.claims)
    }

    /// The name the agent's requests give it, such as `claude-code`, from its claim.
    pub fn learn_agent(&mut self, name: &str) {
        if !name.is_empty() && !self.agents.iter().any(|known| known == name) {
            self.agents.push(name.to_string());
            self.reading = true;
        }
    }

    /// The names the agent's requests give it.
    pub fn agents(&self) -> &[String] {
        &self.agents
    }

    /// Whether the agent may have requests: it is known by name, or its changes named requests
    /// whose agent reading tells.
    pub fn may_have_requests(&self) -> bool {
        !self.agents.is_empty() || !self.marks.is_empty()
    }

    /// Whether the requests are to be read now: a turn ended, a wait for the user's answer began,
    /// a card was answered or the agent's name was learnt. Asking clears it.
    pub fn take_reading(&mut self) -> bool {
        std::mem::take(&mut self.reading)
    }

    /// Whether the answers the agent wasn't given are to be asked for: a turn ended or a card was
    /// answered. Asking clears it.
    pub fn take_delivery(&mut self) -> bool {
        std::mem::take(&mut self.delivery)
    }

    /// Whether the answers the agent wasn't given may be taken for it now: it waits for the user
    /// and is known by name. While it works, its own wait or reading may take them, and anything
    /// left is taken when its turn ends.
    pub fn ready_for_answers(&self) -> bool {
        self.phase == Phase::Ready && !self.agents.is_empty()
    }

    /// Takes in `get_status`'s output for the file at `path`: each of the agent's requests waiting
    /// for the user gets a card, at the end of the conversation, unless its latest card shows it
    /// as it is; a card whose request was answered elsewhere says so, one whose request changed
    /// while it waited is marked revised, and one whose request is gone says that.
    pub fn read_requests(&mut self, path: &str, status: &Value) {
        let Some(found) = status["requests"].as_array() else { return };
        // The agent's own changes tell whose its requests are, as its claim does.
        for request in found {
            if self.marks.iter().any(|(file, mark)| file == path && mark.names(request))
                && let Some(agent) = request["agent"].as_str().filter(|agent| !self.agents.iter().any(|known| known == agent)) {
                    self.agents.push(agent.to_string());
                }
        }
        let mut present = HashSet::new();
        for request in found {
            if !self.agents.iter().any(|agent| request["agent"] == agent.as_str()) {
                continue;
            }
            let fresh = RequestCard::from_status(path, request);
            present.insert(fresh.id.clone());
            let waits = requests::waits_for_user(request);
            let latest = self.entries.iter().rposition(|entry| matches!(entry, Entry::Request(card) if card.path == path && card.id == fresh.id));
            match latest.map(|at| &mut self.entries[at]) {
                Some(Entry::Request(card)) if waits => {
                    if card.waits() && card.asks_as(&fresh) {
                        continue;
                    }
                    if card.waits() {
                        card.standing = Standing::Revised;
                    }
                    self.entries.push(Entry::Request(fresh));
                }
                Some(Entry::Request(card)) => {
                    if card.waits() {
                        card.standing = requests::answered(request).unwrap_or(Standing::Gone);
                    }
                }
                _ if waits => self.entries.push(Entry::Request(fresh)),
                _ => {}
            }
        }
        for entry in &mut self.entries {
            if let Entry::Request(card) = entry
                && card.path == path
                && card.waits()
                && !present.contains(&card.id)
            {
                card.standing = Standing::Gone;
            }
        }
    }

    /// The card at `at` in `entries`.
    pub fn card(&self, at: usize) -> Option<&RequestCard> {
        match self.entries.get(at) {
            Some(Entry::Request(card)) => Some(card),
            _ => None,
        }
    }

    /// The cards waiting for the user's answer, by their place in `entries`.
    pub fn waiting_cards(&self) -> Vec<usize> {
        self.entries.iter().enumerate().filter(|(_, entry)| matches!(entry, Entry::Request(card) if card.waits())).map(|(at, _)| at).collect()
    }

    /// The user's answer on the card at `at`, once crabsim took it (`answer_request`): the card
    /// shows it, and the requests are read again and the answer passed on.
    pub fn card_answered(&mut self, at: usize, answer: Answer, comment: Option<String>) -> Result<(), String> {
        let Some(Entry::Request(card)) = self.entries.get_mut(at) else { return Err("there is no request there".to_string()) };
        if !card.waits() {
            return Err(format!("{} isn't waiting for your answer", card.id));
        }
        let comment = comment.map(|comment| comment.trim().to_string()).filter(|comment| !comment.is_empty());
        if answer.needs_comment() && comment.is_none() {
            return Err(match answer {
                Answer::AskForChanges => "say what you want changed".to_string(),
                _ => "say why you decline it".to_string(),
            });
        }
        card.standing = Standing::Answered { answer, comment };
        card.refusal = None;
        self.reading = true;
        self.delivery = true;
        Ok(())
    }

    /// The user answered a request in the file at `path` elsewhere, such as in What the model must
    /// do: its card is read again, and the agent is given the answer. The file is one the agent
    /// works on from now on, though none of its calls the chat saw named it.
    pub fn answered_elsewhere(&mut self, path: &str) {
        self.note_file(path.to_string());
        self.reading = true;
        self.delivery = true;
    }

    /// crabsim refused the user's answer on the card at `at`, saying why: it still waits.
    pub fn card_refused(&mut self, at: usize, why: String) {
        if let Some(Entry::Request(card)) = self.entries.get_mut(at) {
            card.refusal = Some(why);
            self.reading = true;
        }
    }

    /// Sends the agent what the user said in its requests, from `take_answers`' outputs, as a turn
    /// of crabsim's own, or once its turn ends if it works. Whether it was sent now.
    pub fn tell(&mut self, taken: &[Value]) -> bool {
        let Some(text) = requests::told(taken) else { return false };
        if matches!(self.phase, Phase::Ended(_)) {
            return false;
        }
        if self.phase != Phase::Ready {
            self.told.push(text);
            return false;
        }
        self.prompt_as(text.clone(), None, Entry::Crabsim(text));
        true
    }
}
