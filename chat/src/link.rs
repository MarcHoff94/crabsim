//! The line to the agent: its process, started from a command with the models folder as its
//! working directory, newline-delimited JSON-RPC over its stdin and stdout, read on threads of
//! their own, and `Chat`, a conversation with its link. Nothing runs until a chat is started, and
//! dropping it ends the agent.

use crate::conversation::{Conversation, Sent, Setup};
use crate::login::{LoginWindow, Terminal};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Called from the link's threads whenever something comes in, such as to wake an idle window.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// What comes in from the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Line(String),
    Stderr(String),
    /// Its stdout closed: it ended.
    Closed,
}

/// The agent's command: a program, its arguments and what it adds to the environment, as given
/// to the window or installed from the ACP registry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Claude Code through its ACP adapter, pinned at the version the prototype tried, through npm,
/// which needs Node.js. Installing agents from the ACP registry is spec issue 174's PR 3.
pub const CLAUDE_ADAPTER: &str = "@agentclientprotocol/claude-agent-acp@0.113.0";

impl AgentCommand {
    /// Reads a command line: words split at spaces, with double quotes around a word holding any.
    pub fn parse(line: &str) -> Result<AgentCommand, String> {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        let mut started = false;
        for c in line.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                c if c.is_whitespace() && !quoted => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                c => {
                    word.push(c);
                    started = true;
                }
            }
        }
        if quoted {
            return Err("a quote isn't closed".to_string());
        }
        if started {
            words.push(word);
        }
        let mut words = words.into_iter();
        let program = words.next().ok_or("the command is empty")?;
        Ok(AgentCommand { program, args: words.collect(), env: Vec::new() })
    }

    /// Claude Code through npm's `npx`, which Windows names `npx.cmd`.
    pub fn claude() -> AgentCommand {
        let npx = if cfg!(windows) { "npx.cmd" } else { "npx" };
        AgentCommand { program: npx.to_string(), args: vec!["-y".to_string(), CLAUDE_ADAPTER.to_string()], env: Vec::new() }
    }

    /// As one line, for showing.
    /// The name the agent goes by in crabsim (ADR 0033): set in its environment as
    /// `CRABSIM_AGENT`, so the CLI in its shell acts as it, and given to the `crabsim-mcp` it
    /// starts, so both are the same agent. The name its harness gives crabsim's MCP server when
    /// crabsim knows it, `claude-code` for Claude Code's adapter and `copilot-cli` for GitHub
    /// Copilot's, else the program's name.
    pub fn agent_name(&self) -> String {
        let words: Vec<String> = std::iter::once(&self.program).chain(&self.args).map(|word| word.to_ascii_lowercase()).collect();
        if words.iter().any(|word| word.contains("claude-agent-acp") || word.contains("claude-code")) {
            return "claude-code".to_string();
        }
        if words.iter().any(|word| word.contains("copilot")) {
            return "copilot-cli".to_string();
        }
        let stem = Path::new(&self.program).file_stem().map(|stem| stem.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
        if name.is_empty() { "agent".to_string() } else { name }
    }

    /// The command as crabsim starts it: with `CRABSIM_AGENT` set to its `agent_name` (ADR 0033).
    pub fn started(&self) -> AgentCommand {
        let mut started = self.clone();
        started.env.retain(|(key, _)| key != "CRABSIM_AGENT");
        started.env.push(("CRABSIM_AGENT".to_string(), self.agent_name()));
        started
    }

    pub fn line(&self) -> String {
        std::iter::once(&self.program).chain(&self.args).map(|word| if word.contains(' ') { format!("\"{word}\"") } else { word.clone() }).collect::<Vec<_>>().join(" ")
    }
}

/// Where the `crabsim-mcp` the agent starts is: beside the running program, or in the release
/// build beside its own profile's folder (`target/release` beside `target/ui`), else on the PATH.
pub fn find_mcp() -> PathBuf {
    let name = format!("crabsim-mcp{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        for candidate in [dir.join(&name), dir.join("..").join("release").join(&name)] {
            if candidate.is_file() {
                return candidate.canonicalize().map(|path| plain(&path)).unwrap_or(candidate);
            }
        }
    }
    PathBuf::from(name)
}

/// A path without Windows' `\\?\` prefix, which other programs misread.
pub fn plain(path: &Path) -> PathBuf {
    let text = path.display().to_string();
    if let Some(on_server) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{on_server}"));
    }
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

/// The line to an agent: what to write to it, what came from it, and its process if it has one.
/// It is `Sync`, so a window can keep it in a resource of its own.
pub struct Link {
    writer: Box<dyn Write + Send + Sync>,
    incoming: Mutex<Receiver<Incoming>>,
    /// Shared with the thread that reads its stdout, which sees it end.
    child: Option<Arc<Mutex<Child>>>,
}

impl Link {
    /// A link over a writer and the incoming lines, such as a fake agent on a thread of its own.
    pub fn new(writer: Box<dyn Write + Send + Sync>, incoming: Receiver<Incoming>) -> Link {
        Link { writer, incoming: Mutex::new(incoming), child: None }
    }

    /// Starts the agent's command in `cwd`, reading its stdout and stderr on threads of their own,
    /// which call `waker` after each line.
    pub fn spawn(command: &AgentCommand, cwd: &Path, waker: Waker) -> std::io::Result<Link> {
        let mut process = Command::new(&command.program);
        process.args(&command.args).envs(command.env.iter().map(|(key, value)| (key, value))).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window of its own.
            process.creation_flags(0x0800_0000);
        }
        let mut child = process.spawn()?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");
        let child = Arc::new(Mutex::new(child));
        let (sender, incoming) = channel();
        // The stderr pump's end, which the stdout pump waits for before saying the agent closed, so
        // what the agent said as it ended is there to say why: stdout can close first.
        let (stderr_done, stderr_ended) = channel::<()>();
        pump(stdout, sender.clone(), waker.clone(), Incoming::Line, Some((stderr_ended, child.clone())), None);
        pump(stderr, sender, waker, Incoming::Stderr, None, Some(stderr_done));
        Ok(Link { writer: Box::new(stdin), incoming: Mutex::new(incoming), child: Some(child) })
    }

    /// Writes one message, a line.
    pub fn write(&mut self, line: &str) -> std::io::Result<()> {
        writeln!(self.writer, "{line}")?;
        self.writer.flush()
    }

    /// What came in since last asked, without waiting.
    pub fn read(&mut self) -> Vec<Incoming> {
        let mut read = Vec::new();
        let incoming = self.incoming.get_mut().expect("never poisoned");
        loop {
            match incoming.try_recv() {
                Ok(incoming) => read.push(incoming),
                Err(TryRecvError::Empty) => return read,
                Err(TryRecvError::Disconnected) => {
                    if read.last() != Some(&Incoming::Closed) {
                        read.push(Incoming::Closed);
                    }
                    return read;
                }
            }
        }
    }

    /// Waits up to `timeout` for something to come in, for tests.
    pub fn wait(&mut self, timeout: Duration) -> Option<Incoming> {
        self.incoming.get_mut().expect("never poisoned").recv_timeout(timeout).ok()
    }

    /// How the process ended, once it has, in crabsim's words. It never waits: `Incoming::Closed`
    /// comes only once the process ended, or after a moment (`EXIT_WAIT`).
    pub fn exit_status(&mut self) -> Option<String> {
        let child = self.child.as_ref()?;
        locked(child).try_wait().ok().flatten().map(worded)
    }
}

/// How long an agent that closed its stdout has to end before the conversation says it ended
/// without saying how.
const EXIT_WAIT: Duration = Duration::from_millis(500);

/// How long an agent has to end once its stdin closed, before it is killed.
const END_WAIT: Duration = Duration::from_secs(2);

fn locked(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the process ended within `wait`, holding its lock only to look.
fn ends_within(child: &Mutex<Child>, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        match locked(child).try_wait() {
            Ok(None) => {}
            ended => return ended.is_ok(),
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How a process ended, worded the same on every platform, such as "exit code 1": the standard
/// library says "exit status: 1" on Unix and "exit code: 1" on Windows. A Windows crash's code is
/// given in hex, as Windows writes it, such as "exit code 0xc0000005", and a Unix signal as the
/// standard library words it.
pub(crate) fn worded(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(code) if code < 0 => format!("exit code {:#x}", code as u32),
        Some(code) => format!("exit code {code}"),
        None => status.to_string(),
    }
}

impl Drop for Link {
    /// Ends the agent without waiting for it, since a window drops its chat on its drawing
    /// thread: its stdin closes, which an ACP agent ends on, and a thread of its own kills it if
    /// it is still there two seconds later. `wait_for_ended_agents` waits for that.
    fn drop(&mut self) {
        self.writer = Box::new(std::io::sink());
        let Some(child) = self.child.take() else { return };
        // Counted before the thread starts, so whoever waits next waits for this one too.
        let ending = Ending::new();
        std::thread::spawn(move || {
            let _ending = ending;
            if !ends_within(&child, END_WAIT) {
                let mut child = locked(&child);
                let _ = child.kill();
                let _ = child.wait();
            }
        });
    }
}

/// The agents told to end that haven't yet.
static ENDING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One agent counted in `ENDING` while it lives.
struct Ending;

impl Ending {
    fn new() -> Ending {
        *ENDING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Ending
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        *ENDING.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        ENDING.1.notify_all();
    }
}

/// Waits until every agent whose chat was dropped has ended, two seconds at most and four should the
/// system not let go of one: before a
/// program ends, whose threads end with it and would leave an agent running that doesn't end on
/// its stdin closing, and before an agent's files are replaced, which Windows refuses while it
/// runs. Never on a drawing thread.
pub fn wait_for_ended_agents() {
    let ending = ENDING.0.lock().unwrap_or_else(PoisonError::into_inner);
    drop(ENDING.1.wait_timeout_while(ending, END_WAIT * 2, |ending| *ending > 0));
}

/// Reads lines from `from` on a thread of its own. With `closes`, once `from` ends it waits for
/// the other pump and then the process to end, a moment each at most, and then sends `Incoming::Closed`; `ended` is dropped
/// as this pump ends, telling the other.
fn pump(from: impl std::io::Read + Send + 'static, sender: Sender<Incoming>, waker: Waker, wrap: fn(String) -> Incoming, closes: Option<(Receiver<()>, Arc<Mutex<Child>>)>, ended: Option<Sender<()>>) {
    std::thread::spawn(move || {
        let _ended = ended;
        for line in BufReader::new(from).lines() {
            let Ok(line) = line else { break };
            if sender.send(wrap(line)).is_err() {
                return;
            }
            waker();
        }
        if let Some((other, child)) = closes {
            // Disconnected once the other pump ends; a process that left stderr open to a child
            // of its own is waited for no longer than this.
            let _ = other.recv_timeout(Duration::from_secs(1));
            // Here rather than where the end is taken in, which is a window's drawing thread.
            ends_within(&child, EXIT_WAIT);
            let _ = sender.send(Incoming::Closed);
            waker();
        }
    });
}

/// How long after the time last noted in the log it is noted again.
const STAMP_EVERY: Duration = Duration::from_secs(1);

/// The last lines of the agent's stderr kept, to say why it ended.
const STDERR_KEPT: usize = 12;

/// A conversation with the agent on its link, and the session's log if one is kept.
pub struct Chat {
    conversation: Conversation,
    link: Option<Link>,
    log: Option<std::fs::File>,
    /// When the log last noted the time.
    stamped: Option<Instant>,
    stderr: Vec<String>,
    command: Option<String>,
    /// The agent's command, which its terminal logins run with their own arguments.
    agent: Option<AgentCommand>,
    waker: Option<Waker>,
    /// The window a login runs in.
    login: Option<Box<dyn LoginWindow>>,
}

impl Chat {
    /// Starts the agent's command in its project's working directory (`Project`), and the
    /// conversation with it, keeping every line both ways in `log` if given (`record_to`). One
    /// that can't start is a conversation that ended, saying why.
    pub fn start(command: &AgentCommand, setup: Setup, waker: Waker, log: Option<&Path>) -> Chat {
        // The agent and the crabsim-mcp it starts go by one name, which its shell's CLI acts as
        // (ADR 0033).
        let name = command.agent_name();
        let link = Link::spawn(&command.started(), setup.project.working_directory(), waker.clone());
        let mut conversation = Conversation::new(setup);
        conversation.set_agent_name(&name);
        let mut chat = Chat { conversation, link: None, log: None, stamped: None, stderr: Vec::new(), command: Some(command.line()), agent: Some(command.clone()), waker: Some(waker), login: None };
        if let Some(log) = log
            && let Err(error) = chat.record_to(log) {
                chat.conversation.ended(format!("The chat's log {} can't be written: {error}", log.display()));
                return chat;
            }
        match link {
            Ok(link) => chat.link = Some(link),
            Err(error) => chat.conversation.ended(format!("The agent couldn't start: {} ({error})", command.line())),
        }
        chat.flush();
        chat
    }

    /// The conversation on a link given, such as a fake agent's.
    pub fn on(link: Link, setup: Setup) -> Chat {
        let mut chat = Chat { conversation: Conversation::new(setup), link: Some(link), log: None, stamped: None, stderr: Vec::new(), command: None, agent: None, waker: None, login: None };
        chat.flush();
        chat
    }

    /// The same chat, its agent's terminal logins running `command` with their arguments, as a
    /// chat `start`ed has, for a fake agent standing for an installed one.
    pub fn with_agent(mut self, command: AgentCommand) -> Chat {
        self.agent = Some(command);
        self
    }

    /// Keeps every line from now on, both ways, in `file`, as `-> ` for crabsim's and `<- ` for the agent's,
    /// the agent's stderr as `stderr: `: a recording a fake agent replays.
    pub fn record_to(&mut self, file: &Path) -> std::io::Result<()> {
        self.log = Some(std::fs::OpenOptions::new().create(true).append(true).open(file)?);
        Ok(())
    }

    /// The command the agent was started with.
    pub fn command(&self) -> Option<&str> {
        self.command.as_deref()
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    /// The conversation, for what sends the agent nothing, such as reading requests into cards;
    /// anything it does send goes with the next `poll`.
    pub fn conversation_mut(&mut self) -> &mut Conversation {
        &mut self.conversation
    }

    /// Sends the agent what the user said in its requests (`Conversation::tell`).
    pub fn tell(&mut self, taken: &[serde_json::Value]) -> bool {
        let sent = self.conversation.tell(taken);
        self.flush();
        sent
    }

    /// Writes `line` into the log, after the local time as a comment, to the millisecond with its
    /// offset, when a second or more has passed since the last time noted (spec issue 174, PR 6):
    /// a recording replays as it did, and a trial's log says when each thing happened. The
    /// environment values of MCP servers never go into it (`Conversation::without_values`).
    fn log(&mut self, line: String) {
        let Some(log) = self.log.as_mut() else { return };
        // `-> `, `<- ` or `stderr: ` before what was said.
        let line = match line.split_once(' ') {
            Some((from, said)) => format!("{from} {}", self.conversation.without_values(said)),
            None => line,
        };
        if self.stamped.is_none_or(|stamped| stamped.elapsed() >= STAMP_EVERY) {
            self.stamped = Some(Instant::now());
            let _ = writeln!(log, "# {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z"));
        }
        let _ = writeln!(log, "{line}");
    }

    /// Takes in what came from the agent and sends what the conversation has for it. Whether
    /// anything changed, so the window draws again.
    pub fn poll(&mut self) -> bool {
        let read = self.link.as_mut().map(Link::read).unwrap_or_default();
        let mut changed = !read.is_empty();
        if let Some(outcome) = self.login.as_mut().and_then(|window| window.ended()) {
            self.login = None;
            self.conversation.login_ended(outcome);
            changed = true;
        }
        for incoming in read {
            match incoming {
                Incoming::Line(line) => {
                    self.log(format!("<- {line}"));
                    self.conversation.receive(&line);
                }
                Incoming::Stderr(line) => {
                    self.log(format!("stderr: {line}"));
                    self.stderr.push(line);
                    if self.stderr.len() > STDERR_KEPT {
                        self.stderr.remove(0);
                    }
                }
                Incoming::Closed => {
                    let status = self.link.as_mut().and_then(Link::exit_status);
                    let mut why = match status {
                        Some(status) => format!("The agent ended ({status})"),
                        None => "The agent ended".to_string(),
                    };
                    if !self.stderr.is_empty() {
                        why += &format!(". It said:\n{}", self.stderr.join("\n"));
                    }
                    self.conversation.ended(why);
                    self.link = None;
                }
            }
        }
        self.flush();
        changed
    }

    fn flush(&mut self) {
        for message in self.conversation.outgoing() {
            let line = message.to_string();
            self.log(format!("-> {line}"));
            if let Some(link) = self.link.as_mut()
                && link.write(&line).is_err() {
                    // Its end comes in as Closed.
                    break;
                }
        }
    }

    /// Sends the user's message (`Conversation::send`).
    pub fn send(&mut self, text: &str) -> Sent {
        let sent = self.conversation.send(text);
        self.flush();
        sent
    }

    /// Sends the user's message with the open model and the selection (`Conversation::send_attached`).
    pub fn send_attached(&mut self, text: &str, attached: &crate::conversation::Attached) -> Sent {
        let sent = self.conversation.send_attached(text, attached);
        self.flush();
        sent
    }

    /// Stops the agent's turn, giving back the messages kept for its end (`Conversation::cancel`).
    pub fn cancel(&mut self) -> String {
        let back = self.conversation.cancel();
        self.flush();
        back
    }

    /// Takes back a message kept for the agent and not sent yet (`Conversation::withdraw`).
    pub fn withdraw(&mut self, at: usize) -> Option<String> {
        let back = self.conversation.withdraw(at);
        self.flush();
        back
    }

    /// Answers a permission card (`Conversation::answer`).
    pub fn answer(&mut self, at: usize, choice: usize) -> Result<(), String> {
        let answered = self.conversation.answer(at, choice);
        self.flush();
        answered
    }

    /// Starts the login `id` on the card at `at` (`Conversation::log_in`): a terminal login runs
    /// the agent's own command with the login's arguments, or the program the agent names, in a
    /// window `terminal` opens, in the agent's working directory, and the card shows the command to run
    /// instead if it opens none.
    pub fn log_in(&mut self, at: usize, id: &str, terminal: &dyn Terminal) -> Result<(), String> {
        if let Some(login) = self.conversation.log_in(at, id)? {
            let command = login.command(&self.agent.clone().unwrap_or_default());
            let waker = self.waker.clone().unwrap_or_else(|| Arc::new(|| {}));
            match terminal.open(&command, self.conversation.project().working_directory(), waker) {
                Ok(window) => self.login = Some(window),
                Err(why) => self.conversation.login_shown(command.line(), why),
            }
        }
        self.flush();
        Ok(())
    }

    /// The user ran the login shown in a terminal of their own.
    pub fn logged_in(&mut self) {
        self.conversation.login_ended(Ok(()));
        self.flush();
    }

    /// Opens the earlier conversation `id` (`Conversation::open_earlier`).
    pub fn open_earlier(&mut self, id: &str) -> Result<(), String> {
        let opened = self.conversation.open_earlier(id);
        self.flush();
        opened
    }

    /// Starts a new conversation with the same agent (`Conversation::new_conversation`).
    pub fn new_conversation(&mut self) -> Result<(), String> {
        let opened = self.conversation.new_conversation();
        self.flush();
        opened
    }

    /// The MCP servers beside crabsim's as they are now, for the next conversation
    /// (`Conversation::set_other_servers`).
    pub fn set_other_servers(&mut self, servers: Vec<crabsim_catalogue::McpServer>) {
        self.conversation.set_other_servers(servers);
    }

    /// Asks the agent for its own breakdown of its context (`Conversation::ask_breakdown`).
    pub fn ask_breakdown(&mut self) -> Result<(), String> {
        let asked = self.conversation.ask_breakdown();
        self.flush();
        asked
    }

    /// Lists the next page of earlier conversations.
    pub fn list_more(&mut self) {
        self.conversation.list_more();
        self.flush();
    }

    pub fn set_mode(&mut self, mode: &str) {
        self.conversation.set_mode(mode);
        self.flush();
    }

    pub fn set_setting(&mut self, id: &str, value: &str) {
        self.conversation.set_setting(id, value);
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    /// A window keeps its chat in a resource, which must be `Send` and `Sync`.
    #[test]
    fn a_chat_can_be_kept_in_a_windows_resource() {
        fn shared<T: Send + Sync>() {}
        shared::<super::Chat>();
    }

    /// A crash on Windows, such as an access violation, keeps the hex code Windows writes.
    #[cfg(windows)]
    #[test]
    fn a_windows_crash_is_worded_in_hex() {
        use std::os::windows::process::ExitStatusExt;
        assert_eq!(super::worded(std::process::ExitStatus::from_raw(0xc000_0005)), "exit code 0xc0000005");
        assert_eq!(super::worded(std::process::ExitStatus::from_raw(1)), "exit code 1");
    }
}
