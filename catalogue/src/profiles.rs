//! Agent profiles (ADR 0035, spec issue 254, PR 3): a Markdown file whose header says which agent,
//! which skills and exactly which tools, and whose body is the first message. crabsim ships one,
//! `crabsim`; the user's own are in `agent/profiles/<name>.md` in the user's crabsim folder or the
//! models folder, the models folder's replacing the user's of the same name, and both crabsim's.
//!
//! ```text
//! ---
//! name: analyst
//! description: Reads models and results, changes nothing.
//! agent: claude-acp
//! skills: [agree-and-check]
//! tools:
//!   - Read
//!   - Grep
//!   - crabsim: [get_status, describe_model, run_results]
//!   - mcp: github
//!     command: npx
//!     args: [-y, "@modelcontextprotocol/server-github"]
//!     tools: [list_issues]
//!   - mcp: layout-reader
//! defaults: crabsim
//! ---
//! You read models and results for the user and change nothing.
//! ```
//!
//! The header is a small part of YAML: `key: value`, a list as `[a, b]` or one `- item` a line,
//! and an item of keys, indented under its `- `.
//!
//! An `mcp` entry without a `command` names a server the user added in Settings
//! (`crate::mcp_servers`, spec issue 417), its own `tools` narrowing those agents get of it. An
//! agent working with crabsim's own profile gets every server switched on there; one working with
//! a profile of the user's only those it names.

use crate::defaults::{first_message, FirstMessage, Skill, SkillOrigin, AGENT_FOLDER};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The user's profiles in `agent/`, and crabsim's in `.crabsim/defaults/`.
pub const PROFILES_FOLDER: &str = "profiles";
/// crabsim's own profile, which the chat and the MCP server use when none is chosen.
pub const DEFAULT_PROFILE: &str = "crabsim";

const CRABSIM_PROFILE: &str = include_str!("defaults/profiles/crabsim.md");

/// Which of crabsim's operations an agent has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operations {
    All,
    Named(Vec<String>),
}

impl Operations {
    /// Whether they give an agent the operation `name`, for `audience` (spec issue 353, PR E4):
    /// everyone's when `all` or named, those given by a profile only when named, the user's never.
    /// `crabsim: [all, add_expectations]` gives everything and the one named.
    pub fn gives(&self, name: &str, audience: crate::Audience) -> bool {
        match (self, audience) {
            (_, crate::Audience::User) => false,
            (Operations::All, crate::Audience::Everyone) => true,
            (Operations::All, crate::Audience::Profile) => false,
            (Operations::Named(names), crate::Audience::Everyone) => names.iter().any(|named| named == name || named == "all"),
            (Operations::Named(names), crate::Audience::Profile) => names.iter().any(|named| named == name),
            // Whether the user switched it on is the front-end's to ask (`Catalogue::switched_on`).
            (Operations::All, crate::Audience::Switched) => true,
            (Operations::Named(names), crate::Audience::Switched) => names.iter().any(|named| named == name || named == "all"),
        }
    }
}

/// Another MCP server an agent has, beside crabsim's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Which of its tools the agent may use; all of them when left out.
    pub tools: Option<Vec<String>>,
    /// The tools it is known to have, from when the user last tried it in Settings, so an agent
    /// that can be told so never sees those left out.
    pub known: Vec<String>,
}

/// An MCP server a profile names without its command: one of those in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedServer {
    pub name: String,
    /// Which of its tools the profile gives, of those agents get.
    pub tools: Option<Vec<String>>,
}

/// Where a profile comes from.
pub type ProfileOrigin = SkillOrigin;

/// An agent profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// The agent: an ACP registry id or a command line; the one the user chose when left out.
    pub agent: Option<String>,
    /// The skills by name; all it can have when left out.
    pub skills: Option<Vec<String>>,
    /// The agent's own built-in tools by name; its own defaults when left out.
    pub builtin_tools: Option<Vec<String>>,
    /// crabsim's operations it has: all unless its `tools` narrow them.
    pub operations: Operations,
    /// Other MCP servers: those it gives with their commands, and once `profiles` found it, those
    /// of Settings it gets.
    pub mcp_servers: Vec<McpServer>,
    /// The servers of Settings it names.
    pub named_servers: Vec<NamedServer>,
    /// `defaults: none`: nothing of crabsim's, its first message or its skills.
    pub without_defaults: bool,
    /// Its body: the first message, crabsim's when empty and it keeps crabsim's defaults.
    pub body: String,
    pub origin: ProfileOrigin,
    pub file: Option<PathBuf>,
    /// Why it can't be used, each problem on its own.
    pub problems: Vec<String>,
}

impl Profile {
    /// Reads a profile's text, every problem with it kept with it rather than refused, so a
    /// picker lists it and says why it can't be used. `fallback` names it when its header doesn't.
    pub fn read(text: &str, fallback: &str, origin: ProfileOrigin, file: Option<PathBuf>) -> Profile {
        let text = text.replace("\r\n", "\n");
        let mut problems = Vec::new();
        let (header, body) = match split_header(&text) {
            Some((header, body)) => match parse_header(header) {
                Ok(header) => (header, body),
                Err(why) => {
                    problems.push(format!("its header can't be read: {why}"));
                    (Map::new(), body)
                }
            },
            None => (Map::new(), text.as_str()),
        };
        let text_of = |key: &str| header.get(key).and_then(Value::as_str).map(str::to_string).filter(|value| !value.is_empty());
        let list_of = |key: &str, problems: &mut Vec<String>| match header.get(key) {
            None => None,
            Some(Value::String(word)) if word == "all" => None,
            Some(value) => match strings(value) {
                Some(names) => Some(names),
                None => {
                    problems.push(format!("`{key}` is a list of names or `all`"));
                    None
                }
            },
        };
        let skills = list_of("skills", &mut problems);
        let without_defaults = match text_of("defaults").as_deref() {
            None | Some("crabsim") => false,
            Some("none") => true,
            Some(other) => {
                problems.push(format!("`defaults` is `crabsim` or `none`, not `{other}`"));
                false
            }
        };
        let (mut builtin_tools, mut operations, mut mcp_servers, mut named_servers) = (None, Operations::All, Vec::new(), Vec::new());
        match header.get("tools") {
            None => {}
            Some(Value::Array(entries)) => {
                let mut builtins = Vec::new();
                for entry in entries {
                    match entry {
                        Value::String(name) => builtins.push(name.clone()),
                        Value::Object(fields) if fields.contains_key("crabsim") => {
                            operations = match &fields["crabsim"] {
                                Value::String(all) if all == "all" => Operations::All,
                                value => match strings(value) {
                                    Some(names) => Operations::Named(names),
                                    None => {
                                        problems.push("`crabsim` in `tools` is `all` or a list of crabsim's operations".to_string());
                                        Operations::All
                                    }
                                },
                            }
                        }
                        Value::Object(fields) if fields.contains_key("mcp") => match McpServer::read(fields) {
                            Ok(Entry::Server(server)) => mcp_servers.push(server),
                            Ok(Entry::Named(server)) => named_servers.push(server),
                            Err(why) => problems.push(why),
                        },
                        _ => problems.push(format!("a `tools` entry is a built-in tool's name, `crabsim: …` or `mcp: <name>` with its command, not {entry}")),
                    }
                }
                builtin_tools = Some(builtins);
            }
            Some(_) => problems.push("`tools` is a list, one entry a line under it".to_string()),
        }
        if let Operations::Named(names) = &operations {
            if names.is_empty() || names.iter().all(|name| name == "none") {
                problems.push("it gives none of crabsim's operations, which crabsim's chat needs for its cards, claims and answers: name at least one, or `crabsim: all`".to_string());
            }
            let known: Vec<_> = crate::Catalogue::all_operations().into_iter().filter(|operation| !operation.user_only).map(|operation| operation.name).collect();
            for name in names.iter().filter(|name| *name != "none" && *name != "all" && !known.contains(&name.as_str())) {
                problems.push(format!("`{name}` isn't one of crabsim's operations an agent has"));
            }
        }
        Profile {
            name: text_of("name").unwrap_or_else(|| fallback.to_string()),
            description: text_of("description").unwrap_or_default(),
            agent: text_of("agent"),
            skills,
            builtin_tools,
            operations,
            mcp_servers,
            named_servers,
            without_defaults,
            body: body.trim().to_string(),
            origin,
            file,
            problems,
        }
    }

    /// crabsim's own profile.
    pub fn crabsims() -> Profile {
        Profile::read(CRABSIM_PROFILE, DEFAULT_PROFILE, SkillOrigin::Crabsim, None)
    }

    /// Its text as crabsim writes it into `.crabsim/defaults/profiles/`: crabsim's own with the
    /// first message in its body.
    pub(crate) fn crabsims_text() -> String {
        format!("{}\n{}\n", CRABSIM_PROFILE.replace("\r\n", "\n").trim_end(), first_message())
    }

    /// The first message an agent with this profile is given: its body, or crabsim's while the
    /// body is empty and it keeps crabsim's defaults, with the user's `agents.md`.
    pub fn first_message(&self, models: &Path, home: &Path) -> FirstMessage {
        let mut first = FirstMessage::find(models, home);
        if !self.body.is_empty() {
            first.text = self.body.clone();
        } else if self.without_defaults {
            first.text = String::new();
        }
        first
    }

    /// The skills it gives, from those an agent on the folder can have: those it names, or all,
    /// but crabsim's for a profile without crabsim's defaults.
    pub fn chosen_skills(&self, available: &[Skill]) -> Vec<Skill> {
        available
            .iter()
            .filter(|skill| !(self.without_defaults && skill.origin == SkillOrigin::Crabsim))
            .filter(|skill| self.skills.as_ref().is_none_or(|names| names.contains(&skill.name)))
            .cloned()
            .collect()
    }

    /// Its problems with the skills an agent on the folder can have: each it names must be there.
    pub fn skill_problems(&self, available: &[Skill]) -> Vec<String> {
        let chosen = self.chosen_skills(available);
        self.skills
            .iter()
            .flatten()
            .filter(|name| !chosen.iter().any(|skill| &skill.name == *name))
            .map(|name| format!("its skill `{name}` isn't in {AGENT_FOLDER}/skills/{}", if self.without_defaults { "" } else { " nor one of crabsim's" }))
            .collect()
    }

    /// Gives it the MCP servers of Settings it gets, from crabsim's home: those switched on for
    /// crabsim's own profile, and for the user's those it names, each of which must be there and
    /// switched on.
    fn add_servers(&mut self, home: &Path) {
        if self.origin == SkillOrigin::Crabsim {
            self.mcp_servers.extend(crate::mcp_servers::switched_on(home));
            return;
        }
        if self.named_servers.is_empty() {
            return;
        }
        let kept = match crate::mcp_servers::kept(home) {
            Ok(kept) => kept,
            Err(why) => {
                self.problems.push(why);
                return;
            }
        };
        for named in &self.named_servers {
            match kept.iter().find(|server| server.name == named.name) {
                Some(server) if server.on => self.mcp_servers.push(server.for_agents(named.tools.as_deref())),
                Some(_) => self.problems.push(format!("its MCP server {} is switched off in Settings", named.name)),
                None => self.problems.push(format!("the MCP server {} has no `command`, and there is none of that name in Settings", named.name)),
            }
        }
    }

    /// The `--operations` argument `crabsim-mcp` is narrowed with, if it is narrowed.
    pub fn operations_argument(&self) -> Option<String> {
        match &self.operations {
            Operations::All => None,
            Operations::Named(names) => Some(names.join(",")),
        }
    }
}

/// An `mcp` entry of a profile's `tools`.
enum Entry {
    /// A server with its command.
    Server(McpServer),
    /// One of those in Settings.
    Named(NamedServer),
}

impl McpServer {
    fn read(fields: &Map<String, Value>) -> Result<Entry, String> {
        let name = fields["mcp"].as_str().filter(|name| !name.is_empty()).ok_or("`mcp` in `tools` names the server")?.to_string();
        if name == "crabsim" {
            return Err("`mcp: crabsim` is crabsim's own server: narrow it with `crabsim: […]` instead".to_string());
        }
        let tools = match fields.get("tools") {
            None => None,
            Some(value) => Some(strings(value).ok_or_else(|| format!("the MCP server {name}'s `tools` is a list of its tools"))?),
        };
        let Some(command) = fields.get("command").and_then(Value::as_str).map(str::to_string) else {
            return match ["command", "args", "env"].iter().any(|key| fields.contains_key(*key)) {
                true => Err(format!("the MCP server {name} has no `command`")),
                false => Ok(Entry::Named(NamedServer { name, tools })),
            };
        };
        let args = match fields.get("args") {
            None => Vec::new(),
            Some(value) => strings(value).ok_or_else(|| format!("the MCP server {name}'s `args` is a list"))?,
        };
        let env = match fields.get("env") {
            None => Vec::new(),
            Some(Value::Object(env)) => env.iter().map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_string())).collect(),
            Some(_) => return Err(format!("the MCP server {name}'s `env` is its variables, one `NAME: value` a line under it")),
        };
        Ok(Entry::Server(McpServer { name, command, args, env, tools, known: Vec::new() }))
    }

    /// As ACP's `session/new` gives an MCP server over stdio.
    pub fn to_acp(&self) -> Value {
        serde_json::json!({
            "name": self.name,
            "command": self.command,
            "args": self.args,
            "env": self.env.iter().map(|(name, value)| serde_json::json!({ "name": name, "value": value })).collect::<Vec<_>>(),
        })
    }
}

/// The profiles an agent on the models folder `models` can have, by name: crabsim's, the user's in
/// their crabsim folder `home`, and the models folder's, each replacing one of the same name, with
/// the MCP servers of Settings each gets.
pub fn profiles(models: &Path, home: &Path) -> Vec<Profile> {
    let mut profiles = vec![Profile::crabsims()];
    for (folder, origin) in [(home, SkillOrigin::User), (models, SkillOrigin::Folder)] {
        let Ok(entries) = std::fs::read_dir(folder.join(AGENT_FOLDER).join(PROFILES_FOLDER)) else { continue };
        let mut found: Vec<Profile> = entries
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "md"))
            .filter_map(|entry| {
                let text = std::fs::read_to_string(entry.path()).ok()?;
                let stem = entry.path().file_stem()?.to_string_lossy().to_string();
                Some(Profile::read(&text, &stem, origin, Some(entry.path())))
            })
            .collect();
        found.sort_by(|one, other| one.name.cmp(&other.name));
        for profile in found {
            profiles.retain(|kept| kept.name != profile.name);
            profiles.push(profile);
        }
    }
    let skills = crate::defaults::skills(models, home);
    for profile in &mut profiles {
        profile.add_servers(home);
        let problems = profile.skill_problems(&skills);
        profile.problems.extend(problems);
    }
    // crabsim's first, then by name.
    profiles.sort_by_key(|profile| (profile.name != DEFAULT_PROFILE, profile.name.clone()));
    profiles
}

/// The profile named `name`, or crabsim's own when there is none of that name.
pub fn profile(models: &Path, home: &Path, name: &str) -> Option<Profile> {
    profiles(models, home).into_iter().find(|profile| profile.name == name)
}

fn strings(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => items.iter().map(|item| item.as_str().map(str::to_string)).collect(),
        Value::String(word) => Some(word.split(',').map(|part| part.trim().to_string()).filter(|part| !part.is_empty()).collect()),
        _ => None,
    }
}

/// The header between a first line `---` and the next, and the body after it.
fn split_header(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---").map(|at| (at, at + 4)).or_else(|| rest.starts_with("---").then_some((0, 3)))?;
    let body = &rest[end.1..];
    Some((&rest[..end.0], body.strip_prefix('\n').unwrap_or(body)))
}

/// The header's keys, as JSON: a small part of YAML (see the module's documentation).
pub fn parse_header(header: &str) -> Result<Map<String, Value>, String> {
    let mut lines: Vec<(usize, String)> = header
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|line| (line.len() - line.trim_start().len(), line.trim().to_string()))
        .collect();
    if lines.iter().any(|(_, line)| line.contains('\t')) {
        return Err("indent with spaces, not tabs".to_string());
    }
    let mut at = 0;
    match block(&mut lines, &mut at, 0)? {
        Value::Object(map) if at == lines.len() => Ok(map),
        Value::Object(_) => Err(format!("`{}` is indented more than the keys before it", lines[at].1)),
        _ => Err("it is keys, `name: value`, one a line".to_string()),
    }
}

fn block(lines: &mut [(usize, String)], at: &mut usize, indent: usize) -> Result<Value, String> {
    if *at < lines.len() && (lines[*at].1 == "-" || lines[*at].1.starts_with("- ")) {
        let mut items = Vec::new();
        while *at < lines.len() && lines[*at].0 == indent && (lines[*at].1 == "-" || lines[*at].1.starts_with("- ")) {
            let rest = lines[*at].1.trim_start_matches('-').trim_start().to_string();
            if rest.is_empty() {
                *at += 1;
                items.push(if *at < lines.len() && lines[*at].0 > indent { block(lines, at, lines[*at].0)? } else { Value::Null });
            } else if key_of(&rest).is_some() {
                // An item of keys: its first key where the `- ` was, the rest indented to it.
                lines[*at] = (indent + 2, rest);
                items.push(block(lines, at, indent + 2)?);
            } else {
                items.push(scalar(&rest));
                *at += 1;
            }
        }
        return Ok(Value::Array(items));
    }
    let mut map = Map::new();
    while *at < lines.len() && lines[*at].0 == indent {
        let line = lines[*at].1.clone();
        let (key, value) = key_of(&line).ok_or_else(|| format!("`{line}` isn't `key: value`"))?;
        *at += 1;
        let value = if !value.is_empty() {
            scalar(value)
        } else if *at < lines.len() && (lines[*at].0 > indent || (lines[*at].0 == indent && lines[*at].1.starts_with("- "))) {
            let deeper = lines[*at].0;
            block(lines, at, deeper)?
        } else {
            Value::Null
        };
        map.insert(key.to_string(), value);
    }
    Ok(Value::Object(map))
}

/// A line's key and value, for `key: value` or `key:`; none for a plain word or a quoted text.
fn key_of(line: &str) -> Option<(&str, &str)> {
    if line.starts_with('"') || line.starts_with('\'') || line.starts_with('[') {
        return None;
    }
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    (!key.is_empty() && !key.contains(' ') && (value.is_empty() || value.starts_with(' '))).then(|| (key, value.trim()))
}

fn scalar(text: &str) -> Value {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        return Value::Array(inner.split(',').map(str::trim).filter(|item| !item.is_empty()).map(unquote).map(Value::String).collect());
    }
    Value::String(unquote(text))
}

fn unquote(text: &str) -> String {
    for quote in ['"', '\''] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)) {
            return inner.to_string();
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANALYST: &str = "---\nname: analyst\ndescription: Reads, changes nothing.\nagent: claude-acp\nskills: [agree-and-check]\ntools:\n  - Read\n  - Grep\n  - crabsim: [get_status, describe_model]\n  - mcp: github\n    command: npx\n    args: [-y, \"@modelcontextprotocol/server-github\"]\n    env:\n      GITHUB_HOST: github.com\n    tools: [list_issues]\ndefaults: crabsim\n---\nYou read models and change nothing.\n";

    #[test]
    fn a_profile_says_its_agent_skills_tools_and_first_message() {
        let profile = Profile::read(ANALYST, "x", SkillOrigin::Folder, None);
        assert_eq!(profile.problems, Vec::<String>::new());
        assert_eq!(profile.name, "analyst");
        assert_eq!(profile.agent.as_deref(), Some("claude-acp"));
        assert_eq!(profile.skills, Some(vec!["agree-and-check".to_string()]));
        assert_eq!(profile.builtin_tools, Some(vec!["Read".to_string(), "Grep".to_string()]));
        assert_eq!(profile.operations, Operations::Named(vec!["get_status".to_string(), "describe_model".to_string()]));
        assert_eq!(profile.operations_argument().as_deref(), Some("get_status,describe_model"));
        assert_eq!(
            profile.mcp_servers,
            [McpServer {
                name: "github".to_string(),
                command: "npx".to_string(),
                args: vec!["-y".to_string(), "@modelcontextprotocol/server-github".to_string()],
                env: vec![("GITHUB_HOST".to_string(), "github.com".to_string())],
                tools: Some(vec!["list_issues".to_string()]),
                known: Vec::new(),
            }]
        );
        assert_eq!(profile.body, "You read models and change nothing.");
    }

    #[test]
    fn crabsims_profile_keeps_every_default() {
        let profile = Profile::crabsims();
        assert_eq!((profile.name.as_str(), profile.problems.len()), (DEFAULT_PROFILE, 0));
        assert_eq!((&profile.agent, &profile.skills, &profile.builtin_tools, &profile.operations), (&None, &None, &None, &Operations::All));
        assert!(profile.body.is_empty() && !profile.without_defaults, "its first message is crabsim's");
        assert!(Profile::crabsims_text().ends_with(&format!("{}\n", first_message())));
        let written = Profile::read(&Profile::crabsims_text(), "crabsim", SkillOrigin::Folder, None);
        assert_eq!(written.body, first_message(), "a copy of it reads the same");
    }

    #[test]
    fn a_profile_without_crabsims_operations_or_with_unknown_ones_says_why() {
        let none = Profile::read("---\ntools:\n  - Read\n  - crabsim: none\n---\n", "bare", SkillOrigin::User, None);
        assert!(none.problems.iter().any(|problem| problem.contains("none of crabsim's operations")), "{:?}", none.problems);
        let unknown = Profile::read("---\ntools:\n  - crabsim: [get_status, revoke_claim, fly]\n---\n", "odd", SkillOrigin::User, None);
        assert_eq!(unknown.problems.len(), 2, "the user's own operation and one that doesn't exist: {:?}", unknown.problems);
        let broken = Profile::read("---\ntools: Read\ndefaults: some\n---\n", "broken", SkillOrigin::User, None);
        assert_eq!(broken.problems.len(), 2, "{:?}", broken.problems);
    }

    #[test]
    fn the_models_folders_profiles_replace_the_users_and_crabsims() {
        let root = std::env::temp_dir().join(format!("crabsim-profiles-{}", std::process::id()));
        let (models, home) = (root.join("models"), root.join("home"));
        let write = |folder: &Path, name: &str, text: &str| {
            let profiles = folder.join(AGENT_FOLDER).join(PROFILES_FOLDER);
            std::fs::create_dir_all(&profiles).unwrap();
            std::fs::write(profiles.join(format!("{name}.md")), text).unwrap();
        };
        write(&home, "crabsim", "---\ndescription: Mine.\n---\nTalk German.\n");
        write(&home, "analyst", ANALYST);
        write(&models, "bare", "---\ndefaults: none\nskills: [agree-and-check]\n---\n");
        let found = profiles(&models, &home);
        let names: Vec<_> = found.iter().map(|profile| (profile.name.as_str(), profile.origin)).collect();
        assert_eq!(names, [("crabsim", SkillOrigin::User), ("analyst", SkillOrigin::User), ("bare", SkillOrigin::Folder)]);
        assert_eq!(found[0].first_message(&models, &home).text, "Talk German.");
        let bare = &found[2];
        assert_eq!(bare.first_message(&models, &home).text, "", "nothing of crabsim's");
        assert!(bare.problems.iter().any(|problem| problem.contains("agree-and-check")), "crabsim's skills aren't there without its defaults: {:?}", bare.problems);
        assert!(bare.chosen_skills(&crate::defaults::skills(&models, &home)).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
