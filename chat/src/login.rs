//! Logging in through the agent's own login (ADR 0031, spec issue 174, PR 3). crabsim tells the
//! agent it can run a terminal for logins (`clientCapabilities.auth.terminal`), so an agent such
//! as Claude's adapter offers each login as arguments to its own command, which crabsim runs in a
//! console window of its own; the user logs in there, and crabsim never sees, stores or passes on
//! a credential. A login the agent runs itself is asked of it through `authenticate`.

use crate::link::{AgentCommand, Waker};
use serde_json::Value;
use std::path::Path;

/// A login the agent offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: LoginKind,
}

/// How a login runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginKind {
    /// The agent's own command with these arguments and environment, in a terminal of its own.
    Terminal { args: Vec<String>, env: Vec<(String, String)> },
    /// The agent runs it itself, asked through `authenticate`.
    Agent,
    /// A kind crabsim doesn't run.
    Unknown(String),
}

impl Login {
    pub(crate) fn read(value: &Value) -> Option<Login> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        let kind = match value["type"].as_str() {
            None | Some("agent") => LoginKind::Agent,
            Some("terminal") => LoginKind::Terminal {
                args: value["args"].as_array().map(|args| args.iter().filter_map(|arg| arg.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                env: value["env"].as_object().map(|env| env.iter().filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_string()))).collect()).unwrap_or_default(),
            },
            Some(other) => LoginKind::Unknown(other.to_string()),
        };
        Some(Login { id: text("id")?, name: text("name")?, description: text("description").unwrap_or_default().trim().to_string(), kind })
    }
}

/// The card offering the agent's logins, when it refused a session or a message for want of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginCard {
    /// What the agent said.
    pub why: String,
    pub methods: Vec<Login>,
    pub state: LoginState,
    /// Whether the session opens once logged in, rather than the user sending their message again.
    pub opens_session: bool,
}

/// Where a login card is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginState {
    Waiting,
    /// A login, by its name, runs in its own window or by the agent.
    Running(String),
    /// crabsim couldn't open a window for it, so the user runs `line` in a terminal and says when done.
    ToRun { line: String, why: String },
    Failed(String),
    Done,
}

/// Runs a terminal login: the agent's command in a console window of its own.
pub trait Terminal {
    fn open(&self, command: &AgentCommand, cwd: &Path, waker: Waker) -> Result<Box<dyn LoginWindow>, String>;
}

/// A login's window, open until it ends.
pub trait LoginWindow: Send + Sync {
    /// How the login ended, once its window has closed.
    fn ended(&mut self) -> Option<Result<(), String>>;
}

/// A console window of its own, on Windows through `start`, which gives the program a new console
/// whatever crabsim's own streams are (a console of its own through `CREATE_NEW_CONSOLE` would still
/// be handed crabsim's streams); elsewhere crabsim opens none yet, and the card shows the command.
pub struct ConsoleWindow;

impl Terminal for ConsoleWindow {
    #[cfg(windows)]
    fn open(&self, command: &AgentCommand, cwd: &Path, waker: Waker) -> Result<Box<dyn LoginWindow>, String> {
        use std::os::windows::process::CommandExt;
        let line = console_line(command)?;
        let mut process = std::process::Command::new("cmd.exe");
        process
            // `cmd /c start` alone ends with 0 whatever the login ended with; the `exit` after it
            // passes the login's exit code on, as tried on Windows 11 on 2026-11-30.
            .raw_arg(format!("/c start \"Log in to the agent\" /wait {line} & exit"))
            .envs(command.env.iter().map(|(key, value)| (key, value)))
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            // cmd itself has no window; start opens the login's.
            .creation_flags(0x0800_0000);
        let mut child = process.spawn().map_err(|error| format!("crabsim couldn't open a console window: {error}"))?;
        let outcome = std::sync::Arc::new(std::sync::Mutex::new(None));
        let told = outcome.clone();
        std::thread::spawn(move || {
            let ended = match child.wait() {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(format!("The login ended without logging in ({}).", crate::link::worded(status))),
                Err(error) => Err(format!("crabsim lost the login's window: {error}")),
            };
            *told.lock().expect("never poisoned") = Some(ended);
            waker();
        });
        Ok(Box::new(Window(outcome)))
    }

    #[cfg(not(windows))]
    fn open(&self, _command: &AgentCommand, _cwd: &Path, _waker: Waker) -> Result<Box<dyn LoginWindow>, String> {
        Err("crabsim can't open a terminal window on this platform yet".to_string())
    }
}

/// What `start` runs for the login: `cmd /c` with the command's every word quoted and the whole
/// quoted again, which `cmd /c` takes off. A batch program given straight to `start`, such as
/// `npx.cmd`, would run under `cmd /K`, which mangles a line of quoted words and keeps its window
/// open, as trying it in the window found on 2026-12-01; `cmd /c` also ends with the login's own
/// exit code. cmd reads quotes, percent signs and `& | < > ^` itself, so a word holding any of them
/// can't be passed on, and the card shows the command to run instead.
pub fn console_line(command: &AgentCommand) -> Result<String, String> {
    let words: Vec<&String> = std::iter::once(&command.program).chain(&command.args).collect();
    if words.iter().any(|word| word.contains(['"', '%', '&', '|', '<', '>', '^'])) {
        return Err("its command holds a character cmd reads itself, such as a quote, a percent sign or &, which a console window can't be given".to_string());
    }
    let quoted = words.iter().map(|word| format!("\"{word}\"")).collect::<Vec<_>>().join(" ");
    Ok(format!("cmd /c \"{quoted}\""))
}

#[cfg(windows)]
struct Window(std::sync::Arc<std::sync::Mutex<Option<Result<(), String>>>>);

#[cfg(windows)]
impl LoginWindow for Window {
    fn ended(&mut self) -> Option<Result<(), String>> {
        self.0.lock().expect("never poisoned").take()
    }
}
