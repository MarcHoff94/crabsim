//! Starts an MCP server over stdio to ask which tools it has, and ends it (spec issue 417,
//! `try_mcp_server`): just enough of an MCP client, by hand as newline-delimited JSON-RPC, so the
//! catalogue brings no async runtime. It speaks both ways a server may: the `initialize` handshake
//! of revisions up to 2025-11-25, tried first since every server that knows only the later way
//! refuses it with an error, and then the 2026-07-28 revision's requests that each say their
//! version.

use crate::profiles::McpServer;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How long a server may take in all to start and list its tools: `npx` or `uvx` first downloads
/// one it hasn't got.
pub(crate) const ANSWER_WITHIN: Duration = Duration::from_secs(180);

/// How long a server may take to end once its stdin closes, before it is killed.
const END_WITHIN: Duration = Duration::from_secs(2);

/// The last lines of what a server said that are kept, to say why it failed.
const SAID_KEPT: usize = 12;

/// The most pages of tools read, so a server that always gives another ends.
const PAGES: usize = 100;

const LAST_WITH_HANDSHAKE: &str = "2025-11-25";
const FIRST_WITHOUT_HANDSHAKE: &str = "2026-07-28";

/// A tool a server has.
pub(crate) struct Tool {
    pub name: String,
    pub description: String,
}

/// Why a server's tools couldn't be read.
#[derive(Debug)]
pub(crate) struct Failed {
    pub why: String,
    /// The caller gave up on it.
    pub cancelled: bool,
}

/// The tools `server` has, started in `folder`, as an agent's harness starts it.
pub(crate) fn tools_of(server: &McpServer, folder: &Path, within: Duration, cancelled: &dyn Fn() -> bool) -> Result<Vec<Tool>, Failed> {
    let mut trial = Trial::start(server, folder, within, cancelled)?;
    let handshake = trial.ask(
        "initialize",
        json!({ "protocolVersion": LAST_WITH_HANDSHAKE, "capabilities": {}, "clientInfo": client_info() }),
    )?;
    let (meta, refused) = match handshake {
        Ok(_) => {
            trial.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
            (None, None)
        }
        Err(refused) => {
            let meta = json!({
                "io.modelcontextprotocol/protocolVersion": FIRST_WITHOUT_HANDSHAKE,
                "io.modelcontextprotocol/clientInfo": client_info(),
                "io.modelcontextprotocol/clientCapabilities": {},
            });
            (Some(meta), Some(refused))
        }
    };
    let mut tools: Vec<Tool> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..PAGES {
        let mut params = json!({});
        if let Some(meta) = &meta {
            params["_meta"] = meta.clone();
        }
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let page = match trial.ask("tools/list", params)? {
            Ok(page) => page,
            Err(why) => {
                let refused = refused.map(|refused| format!(" It refused to start a session too: {refused}")).unwrap_or_default();
                return Err(trial.failed(format!("{} started but didn't list its tools: {why}.{refused}", server.name)));
            }
        };
        for tool in page["tools"].as_array().into_iter().flatten() {
            let Some(name) = tool["name"].as_str() else { continue };
            tools.push(Tool { name: name.to_string(), description: tool["description"].as_str().or(tool["title"].as_str()).unwrap_or_default().trim().to_string() });
        }
        let next = page["nextCursor"].as_str().map(str::to_string);
        if next.is_none() || next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(tools)
}

fn client_info() -> Value {
    json!({ "name": "crabsim", "version": env!("CARGO_PKG_VERSION") })
}

/// What a server's output threads send.
enum Said {
    Out(String),
    Err(String),
    /// Its stdout closed.
    Closed,
}

/// A server started for a trial, ended when dropped.
struct Trial<'a> {
    name: String,
    child: Child,
    stdin: Option<ChildStdin>,
    said: Receiver<Said>,
    /// The last lines it wrote that weren't answers.
    lines: VecDeque<String>,
    deadline: Instant,
    within: Duration,
    cancelled: &'a dyn Fn() -> bool,
    next_id: u64,
}

impl<'a> Trial<'a> {
    fn start(server: &McpServer, folder: &Path, within: Duration, cancelled: &'a dyn Fn() -> bool) -> Result<Trial<'a>, Failed> {
        // Windows' `\\?\` prefix, which many programs can't have as their working directory.
        let folder = folder.display().to_string();
        let folder = folder.strip_prefix(r"\\?\").unwrap_or(&folder);
        let mut process = Command::new(program(&server.command, &server.env));
        process.args(&server.args).envs(server.env.iter().map(|(name, value)| (name, value))).current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window of its own.
            process.creation_flags(0x0800_0000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // A group of its own, so what it started ends with it.
            process.process_group(0);
        }
        let mut child = process.spawn().map_err(|error| {
            let why = match error.kind() {
                std::io::ErrorKind::NotFound => format!("{} didn't start: there is no program `{}` on this PC. Install it, or give the full path to it", server.name, server.command),
                _ => format!("{} didn't start: `{}` can't be run ({error})", server.name, server.command),
            };
            Failed { why, cancelled: false }
        })?;
        let (sender, said) = channel();
        let stdin = child.stdin.take();
        read_lines(child.stdout.take().expect("stdout is piped"), sender.clone(), Said::Out, true);
        read_lines(child.stderr.take().expect("stderr is piped"), sender, Said::Err, false);
        Ok(Trial { name: server.name.clone(), child, stdin, said, lines: VecDeque::new(), deadline: Instant::now() + within, within, cancelled, next_id: 1 })
    }

    /// Writes a message. A server that has ended says so by its stdout closing.
    fn send(&mut self, message: &Value) {
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = writeln!(stdin, "{message}").and_then(|()| stdin.flush());
        }
    }

    /// Asks the server `method`, giving its result, or its own words for refusing it.
    fn ask(&mut self, method: &str, params: Value) -> Result<Result<Value, String>, Failed> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self.line()?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                // Not the protocol: a server that logs to its stdout, or says there why it can't start.
                self.keep(line);
                continue;
            };
            if message.get("method").is_some() {
                // A request of the server's: only a ping has an answer.
                if let Some(asked) = message.get("id") {
                    let answer = match message["method"].as_str() {
                        Some("ping") => json!({ "jsonrpc": "2.0", "id": asked, "result": {} }),
                        _ => json!({ "jsonrpc": "2.0", "id": asked, "error": { "code": -32601, "message": "crabsim only asks which tools there are" } }),
                    };
                    self.send(&answer);
                }
                continue;
            }
            if message["id"] != json!(id) {
                continue;
            }
            return Ok(match message.get("error") {
                Some(error) => Err(error["message"].as_str().map_or_else(|| error.to_string(), str::to_string)),
                None => Ok(message["result"].clone()),
            });
        }
    }

    /// The next line the server writes to its stdout.
    fn line(&mut self) -> Result<String, Failed> {
        loop {
            if (self.cancelled)() {
                return Err(Failed { why: format!("stopped trying {}", self.name), cancelled: true });
            }
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(self.failed(format!("{} didn't answer within {} s", self.name, self.within.as_secs())));
            }
            match self.said.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(Said::Out(line)) => return Ok(line),
                Ok(Said::Err(line)) => self.keep(line),
                Ok(Said::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    let status = self.ended(Duration::from_millis(500));
                    let how = status.map(|status| status.code().map_or_else(|| format!(" ({status})"), |code| format!(" (exit code {code})"))).unwrap_or_default();
                    return Err(self.failed(format!("{} ended{how} before it listed its tools", self.name)));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn keep(&mut self, line: String) {
        if line.trim().is_empty() {
            return;
        }
        if self.lines.len() == SAID_KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// A failure saying `why`, with the last lines the server wrote.
    fn failed(&mut self, why: String) -> Failed {
        // What it wrote to stderr as it ended may still be on its way.
        let until = Instant::now() + Duration::from_millis(300);
        while let Ok(said) = self.said.recv_timeout(until.saturating_duration_since(Instant::now())) {
            if let Said::Err(line) = said {
                self.keep(line);
            }
        }
        let why = match self.lines.is_empty() {
            true => why,
            false => format!("{}. It said:\n{}", why.trim_end_matches('.'), Vec::from(std::mem::take(&mut self.lines)).join("\n")),
        };
        Failed { why, cancelled: false }
    }

    /// How the server ended, if it does within `within`.
    fn ended(&mut self, within: Duration) -> Option<std::process::ExitStatus> {
        let until = Instant::now() + within;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                _ => return None,
            }
        }
    }
}

impl Drop for Trial<'_> {
    /// Ends the server: its stdin closes, which an MCP server ends on, and it is killed with
    /// whatever it started if it is still there a moment later.
    fn drop(&mut self) {
        self.stdin = None;
        if self.ended(END_WITHIN).is_some() {
            return;
        }
        let id = self.child.id();
        // `npx` runs the server as a process of its own, which killing `npx` alone would leave.
        #[cfg(unix)]
        let mut kill = Command::new("kill");
        #[cfg(unix)]
        kill.args(["-KILL", "--", &format!("-{id}")]);
        #[cfg(windows)]
        let mut kill = Command::new("taskkill");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            kill.args(["/T", "/F", "/PID", &id.to_string()]).creation_flags(0x0800_0000);
        }
        let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads lines from `from` on a thread of its own, however they are encoded.
fn read_lines(from: impl Read + Send + 'static, sender: Sender<Said>, wrap: fn(String) -> Said, closes: bool) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            line.clear();
            if sender.send(wrap(text)).is_err() {
                return;
            }
        }
        if closes {
            let _ = sender.send(Said::Closed);
        }
    });
}

/// The program `command` names, as it is started: on Windows a command such as `npx` is a script,
/// `npx.cmd`, which is found on the PATH by its extension, as a terminal and an agent's harness
/// find it.
fn program(command: &str, env: &[(String, String)]) -> PathBuf {
    if !cfg!(windows) {
        return PathBuf::from(command);
    }
    let own = env.iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH")).map(|(_, value)| std::ffi::OsString::from(value));
    let path = own.or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    find(command, &std::env::split_paths(&path).collect::<Vec<_>>(), &["exe", "cmd", "bat", "com"]).unwrap_or_else(|| PathBuf::from(command))
}

/// The file `command` names with one of `extensions`, in the first folder of `path` that has one,
/// or where it says when it is a path. None for one that has an extension already or isn't there.
fn find(command: &str, path: &[PathBuf], extensions: &[&str]) -> Option<PathBuf> {
    let command = Path::new(command);
    if command.extension().is_some_and(|given| extensions.iter().any(|extension| given.eq_ignore_ascii_case(extension))) {
        return None;
    }
    let with = |base: PathBuf| {
        extensions.iter().find_map(|extension| {
            let mut file = base.clone().into_os_string();
            file.push(".");
            file.push(extension);
            Some(PathBuf::from(file)).filter(|file| file.is_file())
        })
    };
    if command.components().count() > 1 {
        return with(command.to_path_buf());
    }
    path.iter().find_map(|folder| with(folder.join(command)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_found_by_its_extension_as_windows_finds_it() {
        let folder = std::env::temp_dir().join(format!("crabsim-programs-{}", std::process::id()));
        let (first, second) = (folder.join("first"), folder.join("second"));
        for (place, name) in [(&first, "npx"), (&first, "npx.cmd"), (&second, "npx.exe"), (&second, "server.v2.exe")] {
            std::fs::create_dir_all(place).unwrap();
            std::fs::write(place.join(name), "").unwrap();
        }
        let path = [first.clone(), second.clone()];
        let extensions = ["exe", "cmd"];
        assert_eq!(find("npx", &path, &extensions), Some(first.join("npx.cmd")), "the first folder's, not the script without an extension beside it");
        assert_eq!(find("server.v2", &path, &extensions), Some(second.join("server.v2.exe")));
        assert_eq!(find("npx.cmd", &path, &extensions), None, "named in full, it is started as it is");
        assert_eq!(find(&second.join("npx").display().to_string(), &path, &extensions), Some(second.join("npx.exe")));
        assert_eq!(find("uvx", &path, &extensions), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
