//! The other MCP servers agents in crabsim's chat get beside crabsim's own (ADR 0035 as amended,
//! spec issue 417, PR M1): the user's list in crabsim's home, for every models folder, and the
//! user's operations on it. Each is a program with its arguments, environment values, the tools
//! agents get and a switch, off until the user switches it on. An agent working with crabsim's own
//! profile gets those switched on; a profile of the user's names one to get it
//! (`crate::profiles`).
//!
//! Environment values can hold a password or key. They are kept only in crabsim's home, in a file
//! only the user can read where the system has such rights, and no operation ever gives one back:
//! what they answer names the variables, and `hide_values` takes the values out of what a server
//! says.

use crate::error::{ErrorKind, OperationError};
use crate::mcp_trial;
use crate::profiles::McpServer;
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The file in crabsim's home the servers are kept in.
pub const MCP_SERVERS_FILE: &str = "mcp-servers.json";

/// The longest a server's name is.
const NAME_LIMIT: usize = 40;

/// The shortest environment value `hide_values` looks for inside other text: a shorter one, such
/// as `1` or `debug`, is seldom secret and would take ordinary words out.
const HIDDEN_FROM: usize = 6;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<ListMcpServers>(), entry::<AddMcpServer>(), entry::<SetMcpServer>(), entry::<RemoveMcpServer>(), entry::<TryMcpServer>()]
}

/// A tool a server said it has when it was last tried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// A server as crabsim's home keeps it, its environment values with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeptServer {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<KeptVariable>,
    /// Which of its tools agents get; all of them when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub on: bool,
    /// The tools it said it has when last tried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Vec<McpTool>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeptVariable {
    pub name: String,
    pub value: String,
}

#[derive(Default, Serialize, Deserialize)]
struct KeptFile {
    servers: Vec<KeptServer>,
}

impl KeptServer {
    /// As an agent is given it, with only those of its tools in `narrowed` too, if given.
    pub(crate) fn for_agents(&self, narrowed: Option<&[String]>) -> McpServer {
        let tools = match (&self.tools, narrowed) {
            (Some(tools), Some(narrowed)) => Some(tools.iter().filter(|tool| narrowed.contains(tool)).cloned().collect()),
            (tools, narrowed) => narrowed.map(<[String]>::to_vec).or_else(|| tools.clone()),
        };
        let known = self.found.iter().flatten().map(|tool| tool.name.clone()).collect();
        McpServer {
            name: self.name.clone(),
            command: self.command.clone(),
            args: self.args.clone(),
            env: self.env.iter().map(|variable| (variable.name.clone(), variable.value.clone())).collect(),
            tools,
            known,
        }
    }

    /// `text` without its environment values.
    fn hidden_in(&self, text: &str) -> String {
        hide_values(text, self.env.iter().map(|variable| variable.value.as_str()))
    }
}

/// `text` with every one of `values` in it replaced by `*`, but for those too short to tell from
/// ordinary words.
pub fn hide_values<'a>(text: &str, values: impl IntoIterator<Item = &'a str>) -> String {
    let mut values: Vec<&str> = values.into_iter().filter(|value| value.chars().count() >= HIDDEN_FROM).collect();
    // The longest first, so a value inside another leaves nothing of it.
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    values.into_iter().fold(text.to_string(), |text, value| text.replace(value, "*"))
}

/// The servers kept in `home`; none when it has no list yet. What is wrong with a list that can't
/// be read never quotes it.
pub(crate) fn kept(home: &Path) -> Result<Vec<KeptServer>, String> {
    let file = home.join(MCP_SERVERS_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{} can't be read: {error}", file.display())),
    };
    serde_json::from_str::<KeptFile>(&text)
        .map(|kept| kept.servers)
        .map_err(|error| format!("{} isn't a list of MCP servers crabsim can read (line {}, column {}). Mend it, or remove the file to start a new list", file.display(), error.line(), error.column()))
}

/// The servers switched on in `home`, for an agent working with crabsim's own profile. A list that
/// can't be read gives none, which `list_mcp_servers` tells the user.
pub(crate) fn switched_on(home: &Path) -> Vec<McpServer> {
    kept(home).unwrap_or_default().iter().filter(|server| server.on).map(|server| server.for_agents(None)).collect()
}

/// Changes the list in `home` with `change`, one change at a time over every crabsim open: read,
/// changed and written under a lock.
fn change<T>(home: &Path, change: impl FnOnce(&mut Vec<KeptServer>) -> Result<T, OperationError>) -> Result<T, OperationError> {
    let failed = |error: std::io::Error| OperationError::run_error(format!("the MCP servers can't be kept in {}: {error}", home.display()));
    std::fs::create_dir_all(home).map_err(failed)?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(home.join("mcp-servers.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut servers = kept(home).map_err(OperationError::run_error)?;
    let changed = change(&mut servers)?;
    let mut text = serde_json::to_string_pretty(&KeptFile { servers }).expect("the servers always serialise");
    text.push('\n');
    write_private(&home.join(MCP_SERVERS_FILE), &text).map_err(failed)?;
    Ok(changed)
}

/// Writes `text` into `file` in one step, so it is never half written, readable by the user alone
/// where the system has such rights. On Windows crabsim's home is in the user's own local data.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    let partial: PathBuf = file.with_extension("partial");
    let _ = std::fs::remove_file(&partial);
    let mut options = std::fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut writing = options.open(&partial)?;
    writing.write_all(text.as_bytes())?;
    writing.sync_all()?;
    drop(writing);
    std::fs::rename(&partial, file)
}

fn place_of(servers: &[KeptServer], name: &str) -> Result<usize, OperationError> {
    servers.iter().position(|server| server.name == name).ok_or_else(|| {
        let names: Vec<_> = servers.iter().map(|server| server.name.as_str()).collect();
        OperationError::not_found(match names.is_empty() {
            true => format!("there is no MCP server `{name}`: none is added yet"),
            false => format!("there is no MCP server `{name}`: there are {}", names.join(", ")),
        })
    })
}

/// Refuses a name an agent's harness couldn't tell its tools apart by. They reach it as
/// `mcp__<server>__<tool>`, which crabsim reads too, to refuse the tools the user left out.
fn check_name(name: &str, servers: &[KeptServer], but: Option<usize>) -> Result<(), OperationError> {
    if name.is_empty() || name.len() > NAME_LIMIT || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') || name.contains("__") || name.starts_with('_') || name.ends_with('_') {
        return Err(OperationError::invalid_input(format!(
            "`{name}` can't name an MCP server: use up to {NAME_LIMIT} letters, digits, `-` and single `_` between them, such as `layout-reader`"
        )));
    }
    if name.eq_ignore_ascii_case("crabsim") {
        return Err(OperationError::invalid_input("`crabsim` is crabsim's own MCP server, which agents always have: choose another name"));
    }
    if let Some(taken) = servers.iter().enumerate().find(|(at, server)| Some(*at) != but && server.name.eq_ignore_ascii_case(name)) {
        return Err(OperationError::new(ErrorKind::AlreadyExists, format!("there is an MCP server `{}` already", taken.1.name)));
    }
    Ok(())
}

fn checked_command(command: &str) -> Result<String, OperationError> {
    match command.trim() {
        "" => Err(OperationError::invalid_input("an MCP server needs a `command`: the program that starts it, such as `npx`")),
        command => Ok(command.to_string()),
    }
}

/// The variables given, one without a value keeping the value `before` has.
fn variables(given: Vec<McpVariable>, before: &[KeptVariable]) -> Result<Vec<KeptVariable>, OperationError> {
    let mut variables: Vec<KeptVariable> = Vec::with_capacity(given.len());
    for McpVariable { name, value } in given {
        let name = name.trim().to_string();
        if name.is_empty() || name.contains(['=', '\0']) {
            return Err(OperationError::invalid_input(format!("`{name}` can't name an environment variable")));
        }
        if variables.iter().any(|variable| variable.name == name) {
            return Err(OperationError::invalid_input(format!("the environment variable {name} is given twice")));
        }
        let value = match value {
            Some(value) if value.contains('\0') => return Err(OperationError::invalid_input(format!("the value of {name} holds a character no environment variable can"))),
            Some(value) => value,
            None => before
                .iter()
                .find(|variable| variable.name == name)
                .map(|variable| variable.value.clone())
                .ok_or_else(|| OperationError::invalid_input(format!("the environment variable {name} has no saved value to keep: give its `value`")))?,
        };
        variables.push(KeptVariable { name, value });
    }
    Ok(variables)
}

fn chosen_tools(choice: ToolChoice) -> Result<Option<Vec<String>>, OperationError> {
    match choice {
        ToolChoice::All(_) => Ok(None),
        ToolChoice::Named(tools) if tools.is_empty() => Err(OperationError::invalid_input("agents would get none of its tools: choose at least one, or switch the server off")),
        ToolChoice::Named(tools) => {
            let mut chosen: Vec<String> = Vec::with_capacity(tools.len());
            for tool in tools {
                if !chosen.contains(&tool) {
                    chosen.push(tool);
                }
            }
            Ok(Some(chosen))
        }
    }
}

/// An environment variable as the user gives it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpVariable {
    pub name: String,
    /// Left out, the value saved before stays.
    #[serde(default)]
    pub value: Option<String>,
}

/// Which of a server's tools agents get.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ToolChoice {
    /// `"all"`: every tool, also those a later version of it brings.
    All(AllTools),
    /// Only these, by name.
    Named(Vec<String>),
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllTools {
    All,
}

/// A server as the user is shown it: never its environment values.
#[derive(Debug, Serialize, JsonSchema)]
pub struct McpServerView {
    pub name: String,
    /// The program that starts it.
    pub command: String,
    pub args: Vec<String>,
    /// The names of its environment variables. Their values are never shown once saved.
    pub env: Vec<String>,
    /// Which of its tools agents get: all of them when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// Whether agents get it.
    pub on: bool,
    /// The tools it said it has when last tried, since its command, arguments or environment last
    /// changed: left out when it hasn't been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Vec<McpTool>>,
}

impl From<&KeptServer> for McpServerView {
    fn from(server: &KeptServer) -> McpServerView {
        McpServerView {
            name: server.name.clone(),
            command: server.command.clone(),
            args: server.args.clone(),
            env: server.env.iter().map(|variable| variable.name.clone()).collect(),
            tools: server.tools.clone(),
            on: server.on,
            found: server.found.clone(),
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct McpServerOutput {
    pub server: McpServerView,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListMcpServersInput {}

#[derive(Serialize, JsonSchema)]
pub struct ListMcpServersOutput {
    /// In the order they were added.
    pub servers: Vec<McpServerView>,
}

pub struct ListMcpServers;

impl Operation for ListMcpServers {
    const NAME: &'static str = "list_mcp_servers";
    const DESCRIPTION: &'static str = "For the user: the other MCP servers agents in crabsim's chat can get beside crabsim's own, kept in crabsim's home for every models folder. Environment values are never shown, only their names.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = ListMcpServersInput;
    type Output = ListMcpServersOutput;

    fn run(catalogue: &Catalogue, _: ListMcpServersInput) -> Result<ListMcpServersOutput, OperationError> {
        let servers = kept(catalogue.home()).map_err(OperationError::run_error)?;
        Ok(ListMcpServersOutput { servers: servers.iter().map(McpServerView::from).collect() })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddMcpServerInput {
    /// Letters, digits, `-` and `_`, such as `layout-reader`. Agents see its tools under it.
    pub name: String,
    /// The program that starts it, such as `npx`, without its arguments.
    pub command: String,
    /// Its arguments, one an item. A password or key belongs in `env`, since these are shown.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its environment variables, with their values.
    #[serde(default)]
    pub env: Vec<McpVariable>,
}

pub struct AddMcpServer;

impl Operation for AddMcpServer {
    const NAME: &'static str = "add_mcp_server";
    const DESCRIPTION: &'static str = "For the user: adds an MCP server for agents in crabsim's chat, switched off. It is a program that will run on this PC. Try it with `try_mcp_server`, then switch it on with `set_mcp_server`.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = AddMcpServerInput;
    type Output = McpServerOutput;

    fn run(catalogue: &Catalogue, input: AddMcpServerInput) -> Result<McpServerOutput, OperationError> {
        let command = checked_command(&input.command)?;
        let env = variables(input.env, &[])?;
        change(catalogue.home(), |servers| {
            check_name(&input.name, servers, None)?;
            let server = KeptServer { name: input.name, command, args: input.args, env, tools: None, on: false, found: None };
            let output = McpServerOutput { server: McpServerView::from(&server) };
            servers.push(server);
            Ok(output)
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMcpServerInput {
    /// The server to change. What is left out stays as it is.
    pub name: String,
    /// Its new name.
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    /// All its arguments anew.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// All its environment variables anew, those without a `value` keeping the one saved.
    #[serde(default)]
    pub env: Option<Vec<McpVariable>>,
    /// Which of its tools agents get: `"all"`, or their names.
    #[serde(default)]
    pub tools: Option<ToolChoice>,
    /// On, agents in a new conversation get it; off, they don't.
    #[serde(default)]
    pub on: Option<bool>,
}

pub struct SetMcpServer;

impl Operation for SetMcpServer {
    const NAME: &'static str = "set_mcp_server";
    const DESCRIPTION: &'static str = "For the user: changes an MCP server for agents in crabsim's chat, chooses which of its tools they get, or switches it on or off. A change reaches new conversations; an open one keeps the tools it started with.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = SetMcpServerInput;
    type Output = McpServerOutput;

    fn run(catalogue: &Catalogue, input: SetMcpServerInput) -> Result<McpServerOutput, OperationError> {
        change(catalogue.home(), |servers| {
            let at = place_of(servers, &input.name)?;
            if let Some(name) = &input.new_name {
                check_name(name, servers, Some(at))?;
            }
            let before = &servers[at];
            let mut server = before.clone();
            if let Some(name) = input.new_name {
                server.name = name;
            }
            if let Some(command) = input.command {
                server.command = checked_command(&command)?;
            }
            if let Some(args) = input.args {
                server.args = args;
            }
            if let Some(env) = input.env {
                server.env = variables(env, &before.env)?;
            }
            if let Some(tools) = input.tools {
                server.tools = chosen_tools(tools)?;
            }
            if let Some(on) = input.on {
                server.on = on;
            }
            // Started another way, it may have other tools.
            if (&server.command, &server.args, &server.env) != (&before.command, &before.args, &before.env) {
                server.found = None;
            }
            let output = McpServerOutput { server: McpServerView::from(&server) };
            servers[at] = server;
            Ok(output)
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NamedMcpServerInput {
    /// The server's name.
    pub name: String,
}

#[derive(Serialize, JsonSchema)]
pub struct RemoveMcpServerOutput {
    pub removed: String,
}

pub struct RemoveMcpServer;

impl Operation for RemoveMcpServer {
    const NAME: &'static str = "remove_mcp_server";
    const DESCRIPTION: &'static str = "For the user: removes an MCP server for agents in crabsim's chat, its environment values with it.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = NamedMcpServerInput;
    type Output = RemoveMcpServerOutput;

    fn run(catalogue: &Catalogue, input: NamedMcpServerInput) -> Result<RemoveMcpServerOutput, OperationError> {
        change(catalogue.home(), |servers| {
            let at = place_of(servers, &input.name)?;
            Ok(RemoveMcpServerOutput { removed: servers.remove(at).name })
        })
    }
}

pub struct TryMcpServer;

impl Operation for TryMcpServer {
    const NAME: &'static str = "try_mcp_server";
    const DESCRIPTION: &'static str = "For the user: starts an MCP server in the models folder, asks which tools it has, and ends it. `found` in what it gives lists them. One that doesn't start is refused with what it said. It can take minutes the first time, while a program such as `npx` downloads it.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = NamedMcpServerInput;
    type Output = McpServerOutput;

    fn run(catalogue: &Catalogue, input: NamedMcpServerInput) -> Result<McpServerOutput, OperationError> {
        TryMcpServer::run_cancellable(catalogue, input, &|| false)
    }

    fn run_cancellable(catalogue: &Catalogue, input: NamedMcpServerInput, cancelled: &dyn Fn() -> bool) -> Result<McpServerOutput, OperationError> {
        let servers = kept(catalogue.home()).map_err(OperationError::run_error)?;
        let tried = servers[place_of(&servers, &input.name)?].clone();
        // Not under the lock: it can take minutes.
        let tools = mcp_trial::tools_of(&tried.for_agents(None), catalogue.project().root(), mcp_trial::ANSWER_WITHIN, cancelled)
            .map_err(|failed| OperationError::new(if failed.cancelled { ErrorKind::Cancelled } else { ErrorKind::RunError }, tried.hidden_in(&failed.why)))?;
        let tools: Vec<McpTool> = tools.into_iter().map(|tool| McpTool { name: tool.name, description: tried.hidden_in(&tool.description) }).collect();
        change(catalogue.home(), |servers| {
            let at = place_of(servers, &input.name)?;
            let server = &mut servers[at];
            if (&server.command, &server.args, &server.env) != (&tried.command, &tried.args, &tried.env) {
                return Err(OperationError::new(ErrorKind::Conflict, format!("`{}` was changed while it was tried: try it again", input.name)));
            }
            server.found = Some(tools);
            Ok(McpServerOutput { server: McpServerView::from(&*server) })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_hidden_but_for_those_too_short_to_tell_from_words() {
        let values = ["s3cret-key", "s3cret-key-2", "debug", ""];
        assert_eq!(hide_values("debug: s3cret-key-2 refused, not s3cret-key", values), "debug: * refused, not *");
    }

    #[test]
    fn an_agent_gets_the_tools_chosen_that_its_profile_names_too() {
        let mut server = KeptServer { name: "cad".into(), command: "cad".into(), args: Vec::new(), env: Vec::new(), tools: None, on: true, found: None };
        let named = |tools: &[&str]| tools.iter().map(|tool| tool.to_string()).collect::<Vec<_>>();
        assert_eq!(server.for_agents(None).tools, None);
        assert_eq!(server.for_agents(Some(&named(&["read"]))).tools, Some(named(&["read"])));
        server.tools = Some(named(&["read", "measure"]));
        assert_eq!(server.for_agents(None).tools, Some(named(&["read", "measure"])));
        assert_eq!(server.for_agents(Some(&named(&["measure", "write"]))).tools, Some(named(&["measure"])), "never one the user left out");
    }
}
