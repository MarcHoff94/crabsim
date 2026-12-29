//! The chat's agent (ADR 0031, spec issue 174, PR 3): which one starts when the chat opens, and
//! choosing, installing and updating one from the ACP registry, with no egui types, so it is
//! tested without a window. The agent given with `--agent` starts as it is; otherwise the one the
//! user chose, kept in crabsim's own folder for the user, and with none chosen the chat offers the
//! registry's agents, Claude first. The registry is read only once the chat opens, and read again
//! for updates while a registry agent runs, which the chat offers but never installs by itself.

use crabsim_chat::install::{self, Chosen, Fetch, Home, Installed, Installing, Job, Plan, Progress};
use crabsim_chat::login::Terminal;
use crabsim_chat::registry::{self, Registry};
use crabsim_chat::{AgentCommand, Chat, ConsoleWindow, Setup, Waker};
use std::path::PathBuf;
use std::sync::Arc;

/// Starts a chat on a conversation's setup, waking the window with the waker given: a fake agent
/// in tests, replacing everything else.
pub type Starter = Box<dyn Fn(Setup, Waker) -> Chat + Send + Sync>;

/// Starts an agent's command as a chat: `Chat::start` with the session's log in the window, a fake
/// agent in tests, which see the command an install gave.
pub type Launcher = Box<dyn Fn(&AgentCommand, Setup, Waker) -> Chat + Send + Sync>;

/// Where reading the registry is.
enum Reading {
    Not,
    Going(Job<Registry>),
    Done(Result<Registry, String>),
}

/// The registry, as the picker shows it.
pub enum RegistryShown<'a> {
    /// It is being read.
    Reading,
    Read(&'a Registry),
    /// It can't be read, with why.
    Failed(&'a str),
}

/// The picker shows instead of a conversation: no agent is chosen, or the user is changing it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choosing {
    /// Why the agent chosen before can't start, if it can't.
    pub why: Option<String>,
    /// Why the last install failed.
    pub failed: Option<String>,
}

/// The chat's agent: how it starts, and what the user chose and installed.
pub struct ChatAgent {
    given: Option<AgentCommand>,
    starter: Option<(String, Starter)>,
    /// How a command starts as a chat, when not `Chat::start`.
    launcher: Option<Launcher>,
    /// The file each session is kept in, if any.
    log: Option<PathBuf>,
    home: Option<Home>,
    fetch: Option<Arc<dyn Fetch>>,
    platform: Option<&'static str>,
    terminal: Box<dyn Terminal + Send + Sync>,
    reading: Reading,
    /// Where the registry is read from: the ACP registry's latest list unless the window says.
    registry_url: String,
    choosing: Option<Choosing>,
    installing: Option<(Plan, Installing)>,
    waker: Option<Waker>,
    /// The update the registry offers for the agent chosen from it, worked out as the registry is
    /// read rather than each frame.
    offer: Option<Plan>,
    /// The agents installed from the registry, as last read from crabsim's folder for them.
    installed: Vec<Installed>,
    /// What the agent last started runs, for showing.
    line: String,
    /// The `crabsim-mcp` the agent starts.
    pub mcp: PathBuf,
}

impl Default for ChatAgent {
    fn default() -> ChatAgent {
        ChatAgent {
            given: None,
            starter: None,
            launcher: None,
            log: None,
            home: None,
            fetch: None,
            platform: registry::platform(),
            terminal: Box::new(ConsoleWindow),
            reading: Reading::Not,
            registry_url: registry::URL.to_string(),
            choosing: None,
            installing: None,
            waker: None,
            offer: None,
            installed: Vec::new(),
            line: String::new(),
            mcp: crabsim_chat::find_mcp(),
        }
    }
}

impl ChatAgent {
    /// The agent given as a command, such as with `--agent`, which starts whatever was chosen.
    pub fn give(&mut self, command: AgentCommand) {
        self.line = command.line();
        self.given = Some(command);
    }

    /// Keeps each session's every line in `log`.
    pub fn record_to(&mut self, log: Option<PathBuf>) {
        self.log = log;
    }

    pub fn set_starter(&mut self, line: &str, starter: Starter) {
        self.line = line.to_string();
        self.starter = Some((line.to_string(), starter));
    }

    pub fn set_launcher(&mut self, launcher: Launcher) {
        self.launcher = Some(launcher);
    }

    /// crabsim's own folder for the user's agents, and how the registry and installs are fetched.
    pub fn set_home(&mut self, home: Home, fetch: Arc<dyn Fetch>) {
        home.tidy();
        self.home = Some(home);
        self.fetch = Some(fetch);
    }

    /// Reads the registry from `url` rather than the ACP registry's, such as a file of one's own.
    pub fn set_registry_url(&mut self, url: String) {
        self.registry_url = url;
    }

    /// The platform installs are for, as the registry names it: this one unless a test says.
    pub fn set_platform(&mut self, platform: Option<&'static str>) {
        self.platform = platform;
    }

    /// How a terminal login opens its window: a console window of its own unless a test says.
    pub fn set_terminal(&mut self, terminal: Box<dyn Terminal + Send + Sync>) {
        self.terminal = terminal;
    }

    pub fn terminal(&self) -> &(dyn Terminal + Send + Sync) {
        self.terminal.as_ref()
    }

    pub fn line(&self) -> &str {
        &self.line
    }

    pub fn home(&self) -> Option<&Home> {
        self.home.as_ref()
    }

    /// Starts the agent for a new conversation: the one given or the one chosen, or none, the
    /// picker showing instead. The registry is read for the picker, and for updates of the agent
    /// chosen from it.
    pub fn start(&mut self, setup: Setup, waker: Waker) -> Option<Chat> {
        self.waker = Some(waker.clone());
        if let Some((line, starter)) = &self.starter {
            self.line = line.clone();
            return Some(starter(setup, waker));
        }
        // The profile's agent (ADR 0035): one installed from the registry by its id, else a
        // command line. `--agent` wins over it.
        let profiled = setup.profile.as_ref().and_then(|profile| profile.agent.clone()).filter(|_| self.given.is_none());
        let command = match (&self.given, &self.home) {
            (Some(given), _) => given.clone(),
            (None, home) if profiled.is_some() => {
                let agent = profiled.unwrap_or_default();
                match home.as_ref().and_then(|home| home.agents().installed(&agent).map(|installed| installed.command())) {
                    Some(command) => command,
                    None => match AgentCommand::parse(&agent) {
                        Ok(command) => command,
                        Err(why) => {
                            self.choosing = Some(Choosing { why: Some(format!("The profile's agent {agent} can't start: {why}")), failed: None });
                            self.read_registry(false);
                            return None;
                        }
                    },
                }
            }
            (None, None) => AgentCommand::claude(),
            (None, Some(home)) => {
                let agents = home.agents();
                self.installed = agents.installed.clone();
                match agents.command() {
                    Some(Ok(command)) => {
                        if matches!(agents.chosen, Some(Chosen::Registry(_))) {
                            self.read_registry(false);
                        }
                        // Read already, the registry's update is worked out now; else as it is read.
                        self.offer = self.find_update();
                        command
                    }
                    chosen => {
                        self.choosing = Some(Choosing { why: chosen.and_then(Result::err).map(|why| format!("The agent chosen can't start: {why}")), failed: None });
                        self.read_registry(false);
                        return None;
                    }
                }
            }
        };
        self.choosing = None;
        self.line = command.line();
        Some(match &self.launcher {
            Some(launcher) => launcher(&command, setup, waker),
            None => Chat::start(&command, setup, waker, self.log.as_deref()),
        })
    }

    /// Reads the registry on a thread of its own, unless it was read already or `again`.
    pub fn read_registry(&mut self, again: bool) {
        if matches!(self.reading, Reading::Going(_)) || (matches!(self.reading, Reading::Done(Ok(_))) && !again) {
            return;
        }
        let (Some(fetch), Some(waker)) = (self.fetch.clone(), self.waker.clone()) else { return };
        let url = self.registry_url.clone();
        self.reading = Reading::Going(Job::spawn(waker, move |_| install::fetch_text(fetch.as_ref(), &url).and_then(|text| Registry::read(&text).map_err(|why| format!("what it gave can't be read: {why}")))));
    }

    /// The picker, while it shows.
    pub fn choosing(&self) -> Option<&Choosing> {
        self.choosing.as_ref()
    }

    pub fn registry(&self) -> RegistryShown<'_> {
        match &self.reading {
            Reading::Not | Reading::Going(_) => RegistryShown::Reading,
            Reading::Done(Ok(registry)) => RegistryShown::Read(registry),
            Reading::Done(Err(why)) => RegistryShown::Failed(why),
        }
    }

    /// Shows the picker, to choose another agent.
    pub fn change(&mut self) {
        self.installed = self.home.as_ref().map(|home| home.agents().installed).unwrap_or_default();
        self.choosing = Some(Choosing::default());
        self.read_registry(false);
    }

    /// What installing the registry's agent `id` would do, for the user's consent.
    pub fn plan(&self, id: &str) -> Result<Plan, String> {
        let RegistryShown::Read(registry) = self.registry() else { return Err("The registry hasn't been read.".to_string()) };
        let listed = registry.get(id).ok_or_else(|| format!("The registry lists no {id}."))?;
        let home = self.home.as_ref().ok_or("crabsim has no folder to install agents into.")?;
        install::plan(listed, self.platform, home)
    }

    /// Installs what the user agreed to, on a thread of its own; the picker shows how far it is.
    pub fn install(&mut self, plan: Plan) {
        let (Some(home), Some(fetch), Some(waker)) = (self.home.clone(), self.fetch.clone(), self.waker.clone()) else { return };
        let choosing = self.choosing.get_or_insert_with(Choosing::default);
        choosing.failed = None;
        self.installing = Some((plan.clone(), Installing::start(plan, home, fetch, waker)));
    }

    /// The install going on, with how far it is.
    pub fn installing(&self) -> Option<(&Plan, Option<Progress>)> {
        self.installing.as_ref().map(|(plan, job)| (plan, job.progress()))
    }

    pub fn cancel_install(&mut self) {
        if let Some((_, job)) = &self.installing {
            job.cancel();
        }
    }

    /// The agents installed from the registry, which the picker offers to use as they are.
    pub fn installed(&self) -> &[Installed] {
        &self.installed
    }

    /// Chooses the agent installed from the registry as `id`, as it is installed.
    pub fn use_installed(&mut self, id: &str) -> Result<(), String> {
        let home = self.home.as_ref().ok_or("crabsim has no folder of agents.")?;
        if home.agents().installed(id).is_none() {
            return Err(format!("{id} isn't installed."));
        }
        home.choose(Chosen::Registry(id.to_string()))?;
        self.given = None;
        self.choosing = None;
        self.offer = None;
        Ok(())
    }

    /// Chooses an agent given as a command line, which the registry doesn't list.
    pub fn choose_command(&mut self, line: &str) -> Result<(), String> {
        let command = AgentCommand::parse(line)?;
        match &self.home {
            Some(home) => {
                home.choose(Chosen::Command(line.trim().to_string()))?;
                self.given = None;
            }
            None => self.given = Some(command),
        }
        self.choosing = None;
        self.offer = None;
        Ok(())
    }

    /// The waker the window gave when the chat opened.
    pub fn waker(&self) -> Option<Waker> {
        self.waker.clone()
    }

    /// Takes in what the registry and an install did since last asked: an agent installed, which
    /// the window starts; one that failed shows why in the picker. Whether anything changed.
    pub fn poll(&mut self) -> (bool, Option<Installed>) {
        let mut changed = false;
        if let Reading::Going(job) = &self.reading
            && let Some(outcome) = job.outcome()
        {
            self.reading = Reading::Done(outcome);
            self.offer = self.find_update();
            changed = true;
        }
        let Some(outcome) = self.installing.as_ref().and_then(|(_, job)| job.outcome()) else { return (changed, None) };
        self.installing = None;
        match outcome {
            Ok(installed) => {
                self.given = None;
                self.choosing = None;
                self.offer = self.find_update();
                (true, Some(installed))
            }
            Err(why) => {
                self.choosing.get_or_insert_with(Choosing::default).failed = Some(why);
                (true, None)
            }
        }
    }

    /// The update the registry offers for the agent chosen from it: another version than the one
    /// installed, as what installing it would do.
    pub fn update(&self) -> Option<&Plan> {
        self.offer.as_ref().filter(|_| self.installing.is_none())
    }

    fn find_update(&self) -> Option<Plan> {
        if self.given.is_some() || self.starter.is_some() {
            return None;
        }
        let home = self.home.as_ref()?;
        let agents = home.agents();
        let Some(Chosen::Registry(id)) = &agents.chosen else { return None };
        let installed = agents.installed(id)?;
        let RegistryShown::Read(registry) = self.registry() else { return None };
        let listed = registry.get(id).filter(|listed| listed.version != installed.version)?;
        install::plan(listed, self.platform, home).ok()
    }
}
