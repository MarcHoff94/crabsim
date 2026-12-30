//! crabsim's permission rules (ADR 0031): whose tool a call is, and what the chat does when the
//! agent asks to use it. crabsim answers for its own operations: the read-only ones run without
//! asking, once each, and still show; the changing ones ask the user in crabsim's words, once or
//! for the conversation, and "always" is never passed on for them, so the agent writes no rule
//! for them into the folder it works in. The agent's own tools are the agent's: their prompts come
//! through as it words them, with all their options.

use crabsim_catalogue::McpServer;
use serde_json::Value;
use std::collections::HashMap;

/// crabsim's operations by name, each with whether it only reads.
#[derive(Debug, Clone, Default)]
pub struct Operations {
    read_only: HashMap<String, bool>,
}

impl Operations {
    /// Every operation of crabsim's catalogue, as an agent over MCP sees them, and `edit_model`,
    /// gone since the change operations took its place (spec issue 353, PRs E4 and E8), which an
    /// agent of an earlier crabsim called, so a conversation it recorded still opens as crabsim's.
    pub fn crabsim() -> Operations {
        let offered = crabsim_catalogue::Catalogue::all_operations().into_iter().filter(|operation| !operation.user_only).map(|operation| (operation.name.to_string(), operation.effect == crabsim_catalogue::Effect::ReadOnly));
        Operations::new(offered.chain(std::iter::once(("edit_model".to_string(), false))))
    }

    /// The operations given, each with whether it only reads.
    pub fn new(operations: impl IntoIterator<Item = (String, bool)>) -> Operations {
        Operations { read_only: operations.into_iter().collect() }
    }

    /// Whether `name` only reads, or `None` when crabsim has no such operation.
    pub fn is_read_only(&self, name: &str) -> Option<bool> {
        self.read_only.get(name).copied()
    }
}

/// Whose a tool call is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    /// One of crabsim's operations, through `crabsim-mcp`.
    Crabsim { operation: String, read_only: bool },
    /// One of the agent's own tools, such as reading a file or running a command.
    Agent,
}

/// How a hosted agent names an MCP tool of the server called `crabsim`: Claude Code as
/// `mcp__crabsim__get_status`, and some adapters in the title as `crabsim: get_status`.
const PREFIXES: [&str; 3] = ["mcp__crabsim__", "crabsim: ", "crabsim - "];

/// The agent's plumbing, hidden from the chat: Claude Code loading the tools it defers, such as
/// crabsim's.
const PLUMBING: [&str; 1] = ["ToolSearch"];

/// The names a tool call may carry: Claude's adapter's own tool name in `_meta`, a `name`, and
/// its title.
fn names(call: &Value) -> impl Iterator<Item = &str> {
    [&call["_meta"]["claudeCode"]["toolName"], &call["name"], &call["title"]].into_iter().filter_map(Value::as_str)
}

/// Whose tool `call`, an ACP tool call or update, is: crabsim's when one of its names is one of
/// crabsim's operations behind the MCP server's prefix.
pub fn whose(call: &Value, operations: &Operations) -> Whose {
    for name in names(call) {
        for prefix in PREFIXES {
            let Some(rest) = name.strip_prefix(prefix) else { continue };
            let operation = rest.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
            if let Some(read_only) = operations.is_read_only(operation) {
                return Whose::Crabsim { operation: operation.to_string(), read_only };
            }
        }
    }
    Whose::Agent
}

/// `name` of a server or tool as Claude Code writes it in a tool's name: every character but
/// letters, digits, `-` and `_` as `_`.
fn as_called(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// The tools `server` is known to have that agents don't get, as Claude Code names them.
pub fn left_out(server: &McpServer) -> Vec<String> {
    let Some(tools) = &server.tools else { return Vec::new() };
    server.known.iter().filter(|known| !tools.contains(known)).map(|known| format!("mcp__{}__{}", as_called(&server.name), as_called(known))).collect()
}

/// Why `call` is refused when it is a tool of one of the other MCP servers `servers` that agents
/// don't get, by the agent's profile or in Settings; none for every other call. A server without a
/// list of tools gives all of them.
pub fn outside_profile(call: &Value, servers: &[McpServer]) -> Option<String> {
    for server in servers {
        let Some(tools) = &server.tools else { continue };
        for name in names(call) {
            for prefix in [format!("mcp__{}__", as_called(&server.name)), format!("{}: ", server.name), format!("{} - ", server.name)] {
                let Some(rest) = name.strip_prefix(&prefix) else { continue };
                let tool = rest.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
                if !tools.iter().any(|listed| as_called(listed) == as_called(tool)) {
                    let given = if tools.is_empty() { "none of its tools".to_string() } else { format!("only {}", tools.join(", ")) };
                    return Some(format!("crabsim refused {tool}: of the MCP server {}, the agent gets {given}", server.name));
                }
            }
        }
    }
    None
}

/// Whether `call` is the agent's plumbing, which the chat keeps but doesn't show.
pub fn is_plumbing(call: &Value) -> bool {
    names(call).any(|name| PLUMBING.contains(&name.split_whitespace().next().unwrap_or_default()))
}

/// One of the options an agent offers with a permission prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOption {
    pub id: String,
    pub name: String,
    /// `allow_once`, `allow_always`, `reject_once` or `reject_always`.
    pub kind: String,
}

impl AgentOption {
    /// The options of a `session/request_permission`.
    pub fn list(params: &Value) -> Vec<AgentOption> {
        params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|option| AgentOption {
                id: option["optionId"].as_str().unwrap_or_default().to_string(),
                name: option["name"].as_str().unwrap_or_default().to_string(),
                kind: option["kind"].as_str().unwrap_or_default().to_string(),
            })
            .collect()
    }
}

/// The option of `kind`, such as `allow_once`.
pub fn option_of<'a>(options: &'a [AgentOption], kind: &str) -> Option<&'a AgentOption> {
    options.iter().find(|option| option.kind == kind)
}

/// What the chat does with a permission prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Answers it at once with this option, saying why on the tool call.
    Allow { option: String, why: String },
    /// Asks the user, with these choices.
    Ask(Vec<Choice>),
}

/// A choice on a permission card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub hint: String,
    /// The agent's option it answers with.
    pub option: String,
    /// Choosing it allows the operation for the rest of the conversation, which crabsim keeps
    /// itself.
    pub for_conversation: bool,
}

/// What the chat does when the agent asks to run `whose` with `options`, given the operations the
/// user allowed for this conversation.
pub fn decide(whose: &Whose, options: &[AgentOption], allowed: &dyn Fn(&str) -> bool) -> Decision {
    match whose {
        Whose::Crabsim { operation, read_only } => {
            let once = option_of(options, "allow_once");
            if let Some(once) = once {
                if *read_only {
                    return Decision::Allow { option: once.id.clone(), why: format!("{operation} only reads, so crabsim allowed it without asking") };
                }
                if allowed(operation) {
                    return Decision::Allow { option: once.id.clone(), why: format!("You allowed {operation} for this conversation") };
                }
            }
            // Only the options for once: "always" would make the agent keep a rule of its own,
            // in the folder it works in, for one of crabsim's operations.
            let mut choices = Vec::new();
            if let Some(once) = once {
                choices.push(Choice { label: "Allow once".into(), hint: format!("Lets the agent run {operation} this time"), option: once.id.clone(), for_conversation: false });
                choices.push(Choice {
                    label: "Allow for this conversation".into(),
                    hint: format!("Lets the agent run {operation} without asking until the conversation ends. crabsim remembers it, not the agent"),
                    option: once.id.clone(),
                    for_conversation: true,
                });
            }
            if let Some(reject) = option_of(options, "reject_once") {
                choices.push(Choice { label: "Deny".into(), hint: format!("Refuses {operation} this time: the agent is told"), option: reject.id.clone(), for_conversation: false });
            }
            Decision::Ask(choices)
        }
        // The agent's own: all its options, as it words them.
        Whose::Agent => Decision::Ask(options.iter().map(|option| Choice { label: option.name.clone(), hint: option.kind.replace('_', " "), option: option.id.clone(), for_conversation: false }).collect()),
    }
}
