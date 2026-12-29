//! The other MCP servers agents in crabsim's chat get (ADR 0035 as amended, spec issue 417, PR
//! M2): the list in Settings, the window of each server and what is typed there. The list is the
//! catalogue's, in crabsim's home; it is read, changed and tried away from the drawing thread
//! (`Workspace::ask_servers`, `try_server`), one change at a time in the order asked, a tick
//! showing at once and going back should its change be refused. Plain Rust with no egui types.
//!
//! An environment value is here only from typing it until it is saved: nothing gives it back, so
//! what holds one has no `Debug`.

use crabsim_catalogue::{Catalogue, ErrorKind, McpServer, ProfileOrigin};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often the list is read again while it shows: another crabsim or the CLI may change it.
pub const READ_AGAIN: Duration = Duration::from_secs(10);

/// The most characters of a tool's description its row shows; hovering gives all of it.
const ABOUT_LIMIT: usize = 160;

/// A tool a server said it has when it was last tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    /// What it does, all the server says.
    pub description: String,
    /// The description's first line, for its row.
    pub about: String,
}

/// A server as the catalogue lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// Its command with the arguments, as one line.
    pub line: String,
    /// The names of its environment variables.
    pub env: Vec<String>,
    /// Which of its tools agents get; all of them when none are named.
    pub tools: Option<Vec<String>>,
    pub on: bool,
    /// Its tools, once it was tried as it is now.
    pub found: Option<Vec<Tool>>,
}

fn words(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

impl Server {
    pub fn from_json(server: &Value) -> Server {
        let found = server["found"].as_array().map(|tools| {
            tools
                .iter()
                .map(|tool| {
                    let description = tool["description"].as_str().unwrap_or_default().trim().to_string();
                    let first = description.lines().next().unwrap_or_default().trim();
                    let about = match first.chars().count() > ABOUT_LIMIT {
                        true => format!("{}\u{2026}", first.chars().take(ABOUT_LIMIT).collect::<String>().trim_end()),
                        false => first.to_string(),
                    };
                    Tool { name: tool["name"].as_str().unwrap_or_default().to_string(), description, about }
                })
                .collect()
        });
        Server {
            name: server["name"].as_str().unwrap_or_default().to_string(),
            line: command_line(server["command"].as_str().unwrap_or_default(), &words(&server["args"])),
            env: words(&server["env"]),
            tools: server["tools"].is_array().then(|| words(&server["tools"])),
            on: server["on"].as_bool().unwrap_or_default(),
            found,
        }
    }

    /// Whether agents get its tool `name`.
    pub fn gives(&self, name: &str) -> bool {
        self.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == name))
    }

    /// The names of the tools it was found to have.
    fn has(&self) -> Vec<String> {
        self.found.iter().flatten().map(|tool| tool.name.clone()).collect()
    }

    /// The tools agents were given that it no longer has, as of its last try.
    pub fn gone(&self) -> Vec<&str> {
        let Some(found) = &self.found else { return Vec::new() };
        self.tools.iter().flatten().filter(|tool| !found.iter().any(|has| has.name == **tool)).map(String::as_str).collect()
    }

    /// How many of its tools agents get, in words.
    pub fn tools_words(&self) -> String {
        let plural = |count: usize| if count == 1 { "" } else { "s" };
        match (&self.found, &self.tools) {
            (None, _) => "Not tried yet".to_string(),
            (Some(found), None) => match found.len() {
                0 => "Has no tools".to_string(),
                count => format!("{count} tool{}", plural(count)),
            },
            (Some(found), Some(_)) => {
                let given = found.iter().filter(|tool| self.gives(&tool.name)).count();
                format!("{given} of {} tool{}", found.len(), plural(found.len()))
            }
        }
    }
}

/// `command` and its arguments as one line, a word holding a space or a quote in double quotes,
/// with each quote in it doubled, so `split_line` reads it back the same.
pub fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(|word| match word.is_empty() || word.contains(|c: char| c.is_whitespace() || c == '"') {
            true => format!("\"{}\"", word.replace('"', "\"\"")),
            false => word.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A command line's program and arguments: words split at spaces, with double quotes around one
/// holding a space. Within them two quotes stand for one. A backslash is only itself, as in a
/// Windows path.
pub fn split_line(line: &str) -> Result<(String, Vec<String>), String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                word.get_or_insert_default().push('"');
            }
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    if quoted {
        return Err("A double quote in the command isn't closed.".to_string());
    }
    words.extend(word);
    let mut words = words.into_iter();
    let program = words.next().filter(|program| !program.is_empty()).ok_or("Give the command that starts it, such as `npx -y some-server`.")?;
    Ok((program, words.collect()))
}

/// How the profile the chat's agent works with gets servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// crabsim's own profile: every server switched on.
    Crabsims,
    /// A profile of the user's: those it names.
    Own {
        name: String,
        /// Its file.
        file: Option<String>,
        names: Vec<String>,
        /// Why it can't be used, if it can't.
        problem: Option<String>,
    },
    /// There is no profile of that name any more.
    Gone(String),
}

impl Reach {
    /// What the list has to say about the profile, if anything, and whether that is a problem.
    pub fn note(&self) -> Option<(String, bool)> {
        match self {
            Reach::Crabsims => None,
            Reach::Own { name, problem: Some(problem), .. } => Some((format!("The chat's profile `{name}` can't be used for a new conversation: {problem}."), true)),
            Reach::Own { name, names, .. } if names.is_empty() => {
                Some((format!("The chat works with your profile `{name}`, which gets a server only by naming it. It names none."), false))
            }
            Reach::Own { name, names, .. } => Some((format!("The chat works with your profile `{name}`, which gets only the servers it names: {}.", names.join(", ")), false)),
            Reach::Gone(name) => Some((format!("The chat's profile `{name}` isn't there any more: choose another in the chat."), true)),
        }
    }

    /// What `server`'s window says about the profile when that doesn't name it: how to.
    pub fn how_to_name(&self, server: &str) -> Option<String> {
        match self {
            Reach::Own { name, file, names, .. } if !names.iter().any(|named| named == server) => {
                let place = file.as_ref().map_or_else(|| format!("the profile `{name}`"), |file| format!("`{file}`"));
                Some(format!("The chat works with your profile `{name}`, which doesn't name this server. To give it to that profile's agent, add the line `- mcp: {server}` under `tools:` in {place}."))
            }
            _ => None,
        }
    }
}

/// The list as read once, with what the chat's profile gets of it.
pub struct Read {
    /// Which reading it is: a later one has the higher number.
    number: u64,
    list: Result<Vec<Server>, String>,
    reach: Reach,
    /// The profile it was read for, and the servers that gives a new conversation, unless it
    /// can't be used.
    pub(crate) profile: String,
    pub(crate) given: Option<Vec<McpServer>>,
}

/// Reads the list and what the profile `profile` gets of it.
pub(crate) fn read(catalogue: &Catalogue, profile: &str) -> Read {
    // One at a time, so of two the one with the higher number has the later list.
    static READINGS: Mutex<u64> = Mutex::new(0);
    let mut readings = READINGS.lock().unwrap_or_else(PoisonError::into_inner);
    *readings += 1;
    let list = catalogue
        .call("list_mcp_servers", json!({}))
        .map(|listed| listed["servers"].as_array().into_iter().flatten().map(Server::from_json).collect())
        .map_err(|error| error.message);
    let found = catalogue.profile(profile);
    let reach = match &found {
        None => Reach::Gone(profile.to_string()),
        Some(found) if found.origin == ProfileOrigin::Crabsim => Reach::Crabsims,
        Some(found) => Reach::Own {
            name: found.name.clone(),
            file: found.file.as_ref().map(|file| file.display().to_string().trim_start_matches(r"\\?\").to_string()),
            names: found.named_servers.iter().map(|server| server.name.clone()).collect(),
            problem: Some(found.problems.join("; ")).filter(|problems| !problems.is_empty()),
        },
    };
    let given = found.filter(|found| found.problems.is_empty()).map(|found| found.mcp_servers);
    Read { number: *readings, list, reach, profile: profile.to_string(), given }
}

/// A change to the list, as the catalogue is asked for it. Its input can hold a password.
pub struct Change {
    operation: &'static str,
    input: Value,
    /// The server it changes, by its name before; none for one added.
    server: Option<String>,
    /// The window it was typed in.
    window: Option<u64>,
    /// Try the server once it is saved.
    then_try: bool,
    tick: Option<Tick>,
}

/// A change made by a tick, which shows before it is saved.
#[derive(Clone)]
enum Tick {
    On(String, bool),
    Tools(String, Option<Vec<String>>),
}

impl Tick {
    /// Shows it in the list.
    fn show(&self, list: &mut [Server]) {
        let (Tick::On(name, _) | Tick::Tools(name, _)) = self;
        let Some(server) = list.iter_mut().find(|server| server.name == *name) else { return };
        match self {
            Tick::On(_, on) => server.on = *on,
            // None at all is refused, so it never shows.
            Tick::Tools(_, Some(tools)) if tools.is_empty() => {}
            Tick::Tools(_, tools) => server.tools = tools.clone(),
        }
    }

    fn change(self) -> Change {
        let (server, input) = match &self {
            Tick::On(name, on) => (name.clone(), json!({ "name": name, "on": on })),
            Tick::Tools(name, None) => (name.clone(), json!({ "name": name, "tools": "all" })),
            Tick::Tools(name, Some(tools)) => (name.clone(), json!({ "name": name, "tools": tools })),
        };
        Change { operation: "set_mcp_server", input, server: Some(server), window: None, then_try: false, tick: Some(self) }
    }
}

/// What an answer about the servers is to.
pub enum Of {
    /// Only the list, read again.
    Reading,
    Change { server: Option<String>, window: Option<u64>, then_try: bool },
    Trying(String),
}

/// Why something asked of the servers wasn't done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub why: String,
    /// The user stopped it.
    pub cancelled: bool,
}

/// What came of something asked about the servers, with the list as it is after it.
pub struct Answered {
    of: Of,
    /// The server's name after it.
    made: Result<Option<String>, Refused>,
    pub(crate) read: Read,
}

impl std::fmt::Debug for Answered {
    /// Without the servers a profile gets, which hold their environment values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Answered").field("made", &self.made).field("list", &self.read.list).finish_non_exhaustive()
    }
}

impl Change {
    /// Makes the change and reads the list after it.
    pub(crate) fn make(self, catalogue: &Catalogue, profile: &str) -> Answered {
        let made = catalogue
            .call(self.operation, self.input)
            .map(|output| output["server"]["name"].as_str().map(str::to_string))
            .map_err(|error| Refused { why: error.message, cancelled: false });
        Answered { of: Of::Change { server: self.server, window: self.window, then_try: self.then_try }, made, read: read(catalogue, profile) }
    }
}

/// Only reads the list.
pub(crate) fn only_read(catalogue: &Catalogue, profile: &str) -> Answered {
    Answered { of: Of::Reading, made: Ok(None), read: read(catalogue, profile) }
}

/// Starts `server` to see which tools it has, until `cancelled` is set.
pub(crate) fn try_it(catalogue: &Catalogue, server: String, profile: &str, cancelled: &AtomicBool) -> Answered {
    let tried = catalogue.call_cancellable("try_mcp_server", json!({ "name": server }), &|| cancelled.load(Ordering::Relaxed));
    let made = tried.map(|_| Some(server.clone())).map_err(|error| Refused { cancelled: error.kind == ErrorKind::Cancelled, why: error.message });
    Answered { of: Of::Trying(server), made, read: read(catalogue, profile) }
}

/// An environment variable in a server's window.
#[derive(Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    /// A new value, as typed.
    pub value: String,
    /// It has a value saved, which stays while none is typed. Its name is fixed then.
    pub saved: bool,
}

/// A server's window: what it is saved as and what is typed over it.
pub struct ServerWindow {
    pub id: u64,
    /// The server as last read; none for one not added yet.
    pub server: Option<Server>,
    pub name: String,
    pub line: String,
    pub env: Vec<Variable>,
    /// Why what is typed wasn't saved.
    pub refused: Option<String>,
    /// What is typed is being saved.
    pub saving: bool,
}

impl ServerWindow {
    fn new(id: u64, server: Option<Server>) -> ServerWindow {
        let mut window = ServerWindow { id, server, name: String::new(), line: String::new(), env: Vec::new(), refused: None, saving: false };
        window.as_saved();
        window
    }

    /// The fields as the server is saved, what was typed let go.
    pub fn as_saved(&mut self) {
        let Some(server) = &self.server else { return };
        self.name = server.name.clone();
        self.line = server.line.clone();
        self.env = server.env.iter().map(|name| Variable { name: name.clone(), value: String::new(), saved: true }).collect();
        self.refused = None;
    }

    /// Its title, for its title row and the window bar.
    pub fn title(&self) -> String {
        self.server.as_ref().map_or_else(|| "New MCP server".to_string(), |server| format!("MCP server {}", server.name))
    }

    /// The variables typed, without rows left empty.
    fn variables(&self) -> impl Iterator<Item = &Variable> {
        self.env.iter().filter(|variable| variable.saved || !variable.name.trim().is_empty() || !variable.value.is_empty())
    }

    fn env_changed(&self) -> bool {
        let saved = self.server.as_ref().map_or(&[][..], |server| &server.env);
        self.variables().any(|variable| !variable.saved || !variable.value.is_empty()) || self.variables().count() != saved.len()
    }

    /// Whether anything typed isn't saved.
    pub fn changed(&self) -> bool {
        match &self.server {
            Some(server) => self.name.trim() != server.name || self.line.trim() != server.line || self.env_changed(),
            None => !self.name.trim().is_empty() || !self.line.trim().is_empty() || self.env_changed(),
        }
    }

    /// Whether what is typed can be saved: something is, with a name and a command.
    pub fn can_save(&self) -> bool {
        !self.saving && self.changed() && !self.name.trim().is_empty() && !self.line.trim().is_empty()
    }

    /// The change that saves what is typed.
    fn change(&self, then_try: bool) -> Result<Change, String> {
        let env: Vec<Value> = self
            .variables()
            .map(|variable| match variable.saved && variable.value.is_empty() {
                true => json!({ "name": variable.name }),
                false => json!({ "name": variable.name.trim(), "value": variable.value }),
            })
            .collect();
        let (command, args) = split_line(&self.line)?;
        let name = self.name.trim();
        let (operation, input) = match &self.server {
            None => ("add_mcp_server", json!({ "name": name, "command": command, "args": args, "env": env })),
            Some(server) => {
                let mut input = json!({ "name": server.name });
                if name != server.name {
                    input["new_name"] = json!(name);
                }
                if self.line.trim() != server.line {
                    input["command"] = json!(command);
                    input["args"] = json!(args);
                }
                if self.env_changed() {
                    input["env"] = json!(env);
                }
                ("set_mcp_server", input)
            }
        };
        Ok(Change { operation, input, server: self.server.as_ref().map(|server| server.name.clone()), window: Some(self.id), then_try, tick: None })
    }
}

/// A server being tried.
struct Trying {
    server: String,
    since: Instant,
    cancel: Arc<AtomicBool>,
}

/// What the window does next about the servers.
pub enum Next {
    Read,
    Make(Change),
    /// Try the server, until the flag is set.
    Try(String, Arc<AtomicBool>),
}

/// The list, the servers' windows, and what is asked and not answered yet.
#[derive(Default)]
pub struct McpServers {
    /// None until it is read once.
    list: Option<Result<Vec<Server>, String>>,
    reach: Option<Reach>,
    /// The reading `list` is from.
    number: u64,
    read_at: Option<Instant>,
    reading: bool,
    windows: Vec<ServerWindow>,
    opened: u64,
    waiting: VecDeque<Change>,
    /// A change is being made, with what it ticks, to show until its answer comes.
    changing: Option<Option<Tick>>,
    trying: Vec<Trying>,
    to_try: VecDeque<String>,
    /// What went wrong last with a server, by its name: it didn't start, or a change of it was
    /// refused.
    said: HashMap<String, Said>,
    /// The server the user is asked about removing.
    pub removing: Option<String>,
    /// The window to bring to the front.
    raise: Option<u64>,
}

/// What went wrong with a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// It was tried and gave no tools, with what it said.
    Failed(String),
    /// A change was refused.
    Refused(String),
}

impl Said {
    pub fn why(&self) -> &str {
        match self {
            Said::Failed(why) | Said::Refused(why) => why,
        }
    }
}

impl McpServers {
    /// The list is read again as soon as it shows, such as for another profile.
    pub fn read_again(&mut self) {
        self.read_at = None;
    }

    pub fn list(&self) -> Option<&Result<Vec<Server>, String>> {
        self.list.as_ref()
    }

    pub fn reach(&self) -> Option<&Reach> {
        self.reach.as_ref()
    }

    fn listed(&self) -> &[Server] {
        self.list.as_ref().and_then(|list| list.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    pub fn said(&self, server: &str) -> Option<&Said> {
        self.said.get(server)
    }

    /// How long `server` has been tried for, if it is being tried.
    pub fn trying(&self, server: &str) -> Option<Duration> {
        if self.to_try.iter().any(|name| name == server) {
            return Some(Duration::ZERO);
        }
        self.trying.iter().find(|trying| trying.server == server).map(|trying| trying.since.elapsed())
    }

    /// The open windows, in the order they were opened.
    pub fn windows(&self) -> &[ServerWindow] {
        &self.windows
    }

    pub fn window_mut(&mut self, id: u64) -> Option<&mut ServerWindow> {
        self.windows.iter_mut().find(|window| window.id == id)
    }

    /// The window to bring to the front, once.
    pub fn take_raise(&mut self) -> Option<u64> {
        self.raise.take()
    }

    /// Opens the window of `server`, or of a new one, or brings it forward. Whether it is new.
    pub fn open(&mut self, server: Option<&str>) -> bool {
        let known = self.windows.iter().find(|window| window.server.as_ref().map(|server| server.name.as_str()) == server);
        if let Some(window) = known {
            self.raise = Some(window.id);
            return false;
        }
        let saved = server.and_then(|name| self.listed().iter().find(|listed| listed.name == name).cloned());
        if saved.is_none() && server.is_some() {
            return false;
        }
        self.opened += 1;
        self.windows.push(ServerWindow::new(self.opened, saved));
        self.raise = Some(self.opened);
        true
    }

    /// Closes a window, what was typed there and not saved let go. A trial goes on.
    pub fn close(&mut self, id: u64) {
        self.windows.retain(|window| window.id != id);
    }

    /// Saves what is typed in a window, and then tries the server if asked.
    pub fn save(&mut self, id: u64, then_try: bool) {
        let Some(window) = self.window_mut(id).filter(|window| window.can_save()) else { return };
        match window.change(then_try) {
            Ok(change) => {
                window.saving = true;
                window.refused = None;
                self.waiting.push_back(change);
            }
            Err(why) => window.refused = Some(why),
        }
    }

    fn tick(&mut self, server: &str, tick: Tick) {
        if let Some(Ok(list)) = &mut self.list {
            tick.show(list);
        }
        self.said.remove(server);
        self.waiting.push_back(tick.change());
        self.windows_follow();
    }

    /// Switches a server on or off for agents.
    pub fn switch(&mut self, server: &str, on: bool) {
        self.tick(server, Tick::On(server.to_string(), on));
    }

    /// Gives agents the tool `tool` of a server, or leaves it out. The last one stays, which the
    /// catalogue says why.
    pub fn give_tool(&mut self, server: &str, tool: &str, give: bool) {
        let Some(known) = self.listed().iter().find(|listed| listed.name == server) else { return };
        let mut tools = known.tools.clone().unwrap_or_else(|| known.has());
        tools.retain(|name| name != tool);
        if give {
            tools.push(tool.to_string());
        }
        self.tick(server, Tick::Tools(server.to_string(), Some(tools)));
    }

    /// Gives agents every tool of a server, also those a later version brings, or from now on
    /// only those it has.
    pub fn give_all(&mut self, server: &str, all: bool) {
        let Some(known) = self.listed().iter().find(|listed| listed.name == server) else { return };
        let tools = (!all).then(|| known.has());
        self.tick(server, Tick::Tools(server.to_string(), tools));
    }

    /// Removes a server, once the user confirmed it.
    pub fn remove(&mut self, server: &str) {
        self.said.remove(server);
        self.waiting.push_back(Change { operation: "remove_mcp_server", input: json!({ "name": server }), server: Some(server.to_string()), window: None, then_try: false, tick: None });
    }

    /// Tries a server, unless it is being tried.
    pub fn try_server(&mut self, server: &str) {
        if self.trying(server).is_none() {
            self.said.remove(server);
            self.to_try.push_back(server.to_string());
        }
    }

    /// Stops trying a server.
    pub fn stop_trying(&mut self, server: &str) {
        self.to_try.retain(|name| name != server);
        for trying in self.trying.iter().filter(|trying| trying.server == server) {
            trying.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Whether a server is being stopped, which can take a moment.
    pub fn stopping(&self, server: &str) -> bool {
        self.trying.iter().any(|trying| trying.server == server && trying.cancel.load(Ordering::Relaxed))
    }

    /// What to ask the catalogue next, until there is nothing: a change once the one before it is
    /// answered, a server to try, or the list again while it `shows`.
    pub fn next(&mut self, shows: bool) -> Option<Next> {
        if self.changing.is_none() && let Some(change) = self.waiting.pop_front() {
            self.changing = Some(change.tick.clone());
            return Some(Next::Make(change));
        }
        // After the changes, since one may be the server's own.
        if self.changing.is_none() && let Some(server) = self.to_try.pop_front() {
            let cancel = Arc::new(AtomicBool::new(false));
            self.trying.push(Trying { server: server.clone(), since: Instant::now(), cancel: cancel.clone() });
            return Some(Next::Try(server, cancel));
        }
        let due = self.read_at.is_none_or(|at| at.elapsed() >= READ_AGAIN);
        if (shows || !self.windows.is_empty()) && due && !self.reading && self.changing.is_none() {
            self.reading = true;
            return Some(Next::Read);
        }
        None
    }

    /// Takes in what came of something asked.
    pub fn came(&mut self, answered: Answered) {
        let Answered { of, made, read } = answered;
        let mut told = None;
        match of {
            Of::Reading => self.reading = false,
            Of::Trying(server) => {
                self.trying.retain(|trying| trying.server != server);
                if let Err(refused) = made
                    && !refused.cancelled
                {
                    self.said.insert(server, Said::Failed(refused.why));
                }
            }
            Of::Change { server, window, then_try } => {
                self.changing = None;
                match made {
                    Ok(now) => {
                        // Started another way or under another name, what it said last is old.
                        if window.is_some() && let Some(server) = &server {
                            self.said.remove(server);
                        }
                        if then_try && let Some(now) = &now {
                            self.try_server(now);
                        }
                        told = window.zip(now);
                    }
                    Err(refused) => match window {
                        Some(id) => {
                            if let Some(window) = self.window_mut(id) {
                                (window.saving, window.refused) = (false, Some(refused.why));
                            }
                        }
                        None => {
                            self.said.extend(server.map(|server| (server, Said::Refused(refused.why))));
                        }
                    },
                }
            }
        }
        if let Some((id, now)) = told {
            let server = read.list.as_ref().ok().and_then(|list| list.iter().find(|server| server.name == now).cloned());
            if let Some(window) = self.window_mut(id) {
                window.saving = false;
                if server.is_some() {
                    window.server = server;
                    window.as_saved();
                }
            }
        }
        if read.number > self.number {
            self.number = read.number;
            let mut list = read.list;
            // What is ticked and not saved yet goes on showing.
            if let Ok(list) = &mut list {
                self.changing.iter().flatten().chain(self.waiting.iter().filter_map(|change| change.tick.as_ref())).for_each(|tick| tick.show(list));
            }
            self.list = Some(list);
            self.reach = Some(read.reach);
            self.read_at = Some(Instant::now());
        }
        self.windows_follow();
    }

    /// The windows as their servers are listed now: what is typed stays, a window with nothing
    /// typed shows the server as it is, and one whose server is gone closes.
    fn windows_follow(&mut self) {
        let Some(Ok(list)) = &self.list else { return };
        self.windows.retain_mut(|window| {
            let Some(server) = &window.server else { return true };
            let Some(listed) = list.iter().find(|listed| listed.name == server.name) else { return window.saving };
            if listed != server {
                let changed = window.changed();
                window.server = Some(listed.clone());
                if !changed {
                    window.as_saved();
                }
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_reads_back_as_the_command_and_arguments_it_shows() {
        for words in [
            vec!["npx", "-y", "@scope/server", "/data"],
            vec![r"C:\Program Files\nodejs\npx.cmd", "-y", r"C:\my layouts\"],
            vec!["server", "", "two  spaces", r#"{"a": "b"}"#, "\"", "tab\there"],
        ] {
            let args: Vec<String> = words[1..].iter().map(|word| word.to_string()).collect();
            let line = command_line(words[0], &args);
            assert_eq!(split_line(&line), Ok((words[0].to_string(), args)), "{line}");
        }
        assert_eq!(split_line("  npx   -y  "), Ok(("npx".to_string(), vec!["-y".to_string()])));
        assert!(split_line("npx \"C:\\my layouts").is_err());
        assert!(split_line("  ").is_err() && split_line("\"\" x").is_err());
    }

    fn server(name: &str, more: Value) -> Server {
        let mut json = json!({ "name": name, "command": "npx", "args": ["-y", name], "env": ["KEY"], "on": false });
        json.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        Server::from_json(&json)
    }

    fn answered(number: u64, of: Of, made: Result<Option<String>, Refused>, list: Vec<Server>) -> Answered {
        Answered { of, made, read: Read { number, list: Ok(list), reach: Reach::Crabsims, profile: "crabsim".into(), given: None } }
    }

    fn listing(list: Vec<Server>) -> McpServers {
        let mut servers = McpServers::default();
        assert!(matches!(servers.next(true), Some(Next::Read)));
        assert!(servers.next(true).is_none(), "read once at a time");
        servers.came(answered(1, Of::Reading, Ok(None), list));
        assert!(servers.next(true).is_none(), "and not again at once");
        servers
    }

    fn tools(names: &[&str]) -> Value {
        json!(names.iter().map(|name| json!({ "name": name, "description": format!("{name} it.\nMore.") })).collect::<Vec<_>>())
    }

    fn change(servers: &mut McpServers) -> Change {
        match servers.next(false) {
            Some(Next::Make(change)) => change,
            _ => panic!("a change waits"),
        }
    }

    #[test]
    fn a_tick_shows_at_once_and_goes_back_when_it_is_refused() {
        let mut servers = listing(vec![server("cad", json!({}))]);
        servers.switch("cad", true);
        servers.switch("cad", false);
        servers.switch("cad", true);
        assert!(servers.listed()[0].on);
        let first = change(&mut servers);
        assert_eq!(first.input, json!({ "name": "cad", "on": true }));
        assert!(servers.next(false).is_none(), "one change at a time");
        let of = || Of::Change { server: Some("cad".into()), window: None, then_try: false };
        servers.came(answered(2, of(), Ok(Some("cad".into())), vec![server("cad", json!({ "on": false }))]));
        assert!(servers.listed()[0].on, "the later ticks show on");
        assert_eq!(change(&mut servers).input["on"], false);
        servers.came(answered(3, of(), Ok(Some("cad".into())), vec![server("cad", json!({}))]));
        change(&mut servers);
        let refused = Refused { why: "the disk is full".into(), cancelled: false };
        servers.came(answered(4, of(), Err(refused), vec![server("cad", json!({}))]));
        assert!(!servers.listed()[0].on, "refused, it is as it was");
        assert_eq!(servers.said("cad"), Some(&Said::Refused("the disk is full".into())));
    }

    #[test]
    fn the_tools_agents_get_are_ticked_one_by_one_or_all() {
        let mut servers = listing(vec![server("cad", json!({ "found": tools(&["read", "measure", "write"]) }))]);
        assert_eq!(servers.listed()[0].tools_words(), "3 tools");
        assert_eq!(servers.listed()[0].found.as_ref().unwrap()[0].about, "read it.");
        servers.give_tool("cad", "write", false);
        assert_eq!(servers.listed()[0].tools_words(), "2 of 3 tools");
        assert_eq!(change(&mut servers).input["tools"], json!(["read", "measure"]));
        servers.changing = None;
        servers.give_all("cad", true);
        assert_eq!(change(&mut servers).input["tools"], "all");
        servers.changing = None;
        servers.give_all("cad", false);
        assert_eq!(change(&mut servers).input["tools"], json!(["read", "measure", "write"]));
        servers.changing = None;
        for tool in ["read", "measure", "write"] {
            servers.give_tool("cad", tool, false);
        }
        assert_eq!(servers.listed()[0].tools, Some(vec!["write".to_string()]), "never none, which the catalogue refuses");
        let gone = server("cad", json!({ "found": tools(&["read"]), "tools": ["read", "old"] }));
        assert_eq!((gone.gone(), gone.tools_words()), (vec!["old"], "1 of 1 tool".to_string()));
    }

    #[test]
    fn a_window_saves_only_what_was_changed_and_keeps_saved_values() {
        let mut servers = listing(vec![server("cad", json!({}))]);
        assert!(servers.open(Some("cad")));
        assert!(!servers.open(Some("cad")), "brought forward");
        let id = servers.take_raise().unwrap();
        let window = servers.window_mut(id).unwrap();
        assert!(!window.changed() && !window.can_save());
        window.env.push(Variable { name: String::new(), value: String::new(), saved: false });
        assert!(!window.changed(), "an empty row is nothing");
        window.env[1] = Variable { name: "HOST".into(), value: "cad.local".into(), saved: false };
        servers.save(id, true);
        assert_eq!(change(&mut servers).input, json!({ "name": "cad", "env": [{ "name": "KEY" }, { "name": "HOST", "value": "cad.local" }] }));
        let saved = server("cad", json!({ "env": ["KEY", "HOST"] }));
        servers.came(answered(2, Of::Change { server: Some("cad".into()), window: Some(id), then_try: true }, Ok(Some("cad".into())), vec![saved]));
        let window = servers.window_mut(id).unwrap();
        assert!(!window.changed() && window.env.iter().all(|variable| variable.saved && variable.value.is_empty()), "the value isn't kept here once saved");
        assert!(matches!(servers.next(false), Some(Next::Try(server, _)) if server == "cad"));
        assert!(servers.trying("cad").is_some());
        servers.stop_trying("cad");
        assert!(servers.stopping("cad"));
        servers.came(answered(3, Of::Trying("cad".into()), Err(Refused { why: "stopped".into(), cancelled: true }), vec![server("cad", json!({}))]));
        assert!(servers.trying("cad").is_none() && servers.said("cad").is_none(), "stopping it is no failure");
    }

    #[test]
    fn what_is_typed_stays_while_the_list_changes_and_after_a_refusal() {
        let mut servers = listing(vec![server("cad", json!({}))]);
        servers.open(Some("cad"));
        servers.open(None);
        let [cad, new] = [0, 1].map(|at| servers.windows()[at].id);
        servers.window_mut(cad).unwrap().line = "uvx cad".into();
        servers.window_mut(new).unwrap().name = "cad".into();
        servers.window_mut(new).unwrap().line = "x".into();
        servers.save(new, false);
        change(&mut servers);
        let refused = Refused { why: "there is an MCP server `cad` already".into(), cancelled: false };
        servers.came(answered(2, Of::Change { server: None, window: Some(new), then_try: false }, Err(refused), vec![server("cad", json!({ "on": true }))]));
        let window = servers.window_mut(new).unwrap();
        assert!(window.refused.is_some() && window.can_save() && window.name == "cad");
        let window = servers.window_mut(cad).unwrap();
        assert!(window.line == "uvx cad" && window.server.as_ref().unwrap().on);
        servers.came(answered(3, Of::Reading, Ok(None), Vec::new()));
        assert_eq!(servers.windows().iter().map(|window| window.id).collect::<Vec<_>>(), [new], "a server gone takes its window with it");
        // An older reading that comes later changes nothing.
        servers.came(answered(2, Of::Reading, Ok(None), vec![server("cad", json!({}))]));
        assert!(servers.listed().is_empty());
    }
}
