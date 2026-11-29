//! Recorded ACP sessions and the fake agent that replays them, so the chat is tested with no
//! Node, login or tokens. A recording is the log `Chat::record_to` keeps, and the prototype kept:
//! a line `-> {…}` for each message crabsim sent, `<- {…}` for each the agent sent, in the order
//! crabsim saw them; `stderr: …`, `#` comments and blank lines are skipped.
//!
//! Replaying, the fake agent sends its lines up to the next one crabsim sent, then waits for
//! crabsim's message and checks it against that line, and so on. A recorded message is a pattern:
//! every field it has must match, a string `"*"` matches anything, and the fields that differ from
//! one machine to the next (`cwd`, `mcpServers`, `clientInfo`) are never compared.

use crate::conversation::Conversation;
use crate::link::{Incoming, Link, Waker};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A step of a recording.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// What crabsim sent, as a pattern.
    Crabsim(Value),
    /// What the agent sent, a line as it is.
    Agent(String),
}

/// A recorded session.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub steps: Vec<Step>,
}

impl Recording {
    /// Reads a recording's text, saying which line is wrong.
    pub fn parse(text: &str) -> Result<Recording, String> {
        let mut steps = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim_end();
            if let Some(json) = line.strip_prefix("-> ") {
                steps.push(Step::Crabsim(serde_json::from_str(json).map_err(|error| format!("line {}: {error}", number + 1))?));
            } else if let Some(json) = line.strip_prefix("<- ") {
                serde_json::from_str::<Value>(json).map_err(|error| format!("line {}: {error}", number + 1))?;
                steps.push(Step::Agent(json.to_string()));
            } else if !(line.trim().is_empty() || line.starts_with('#') || line.starts_with("stderr:")) {
                return Err(format!("line {}: neither `-> `, `<- `, `stderr:` nor a comment", number + 1));
            }
        }
        Ok(Recording { steps })
    }

    pub fn read(path: &Path) -> Result<Recording, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Recording::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// The fields of crabsim's messages that differ between machines and are never compared.
const UNCOMPARED: [&str; 3] = ["cwd", "mcpServers", "clientInfo"];

/// Whether `actual` matches the recorded `pattern`, or where it doesn't.
pub fn matches(pattern: &Value, actual: &Value) -> Result<(), String> {
    fn at(pattern: &Value, actual: &Value, place: &str) -> Result<(), String> {
        match (pattern, actual) {
            (Value::String(wild), _) if wild == "*" => Ok(()),
            (Value::Object(fields), Value::Object(actual_fields)) => {
                for (key, value) in fields {
                    if UNCOMPARED.contains(&key.as_str()) {
                        continue;
                    }
                    let Some(actual) = actual_fields.get(key) else { return Err(format!("{place}/{key} is missing")) };
                    at(value, actual, &format!("{place}/{key}"))?;
                }
                Ok(())
            }
            (Value::Array(items), Value::Array(actual_items)) => {
                if items.len() != actual_items.len() {
                    return Err(format!("{place} has {} items, not {}", actual_items.len(), items.len()));
                }
                items.iter().zip(actual_items).enumerate().try_for_each(|(index, (item, actual))| at(item, actual, &format!("{place}/{index}")))
            }
            _ if pattern == actual => Ok(()),
            _ => Err(format!("{place} is {actual}, not {pattern}")),
        }
    }
    at(pattern, actual, "")
}

/// A recording replayed against a conversation directly, with no threads: the fake agent and the
/// conversation take turns, so a test acts as the user between exchanges.
pub struct Replay {
    steps: std::collections::VecDeque<Step>,
    sent: std::collections::VecDeque<Value>,
}

impl Replay {
    pub fn new(recording: Recording) -> Replay {
        Replay { steps: recording.steps.into(), sent: Default::default() }
    }

    /// Plays the agent's lines and checks crabsim's messages until the recording waits for a
    /// message crabsim hasn't sent, such as one the user hasn't typed yet, or ends.
    pub fn exchange(&mut self, conversation: &mut Conversation) -> Result<(), String> {
        loop {
            self.sent.extend(conversation.outgoing());
            match self.steps.front() {
                None => return Ok(()),
                Some(Step::Agent(line)) => {
                    conversation.receive(line);
                    self.steps.pop_front();
                }
                Some(Step::Crabsim(pattern)) => {
                    let Some(actual) = self.sent.pop_front() else { return Ok(()) };
                    matches(pattern, &actual).map_err(|why| format!("crabsim sent {actual}\nwhere the recording has {pattern}:\n{why}"))?;
                    self.steps.pop_front();
                }
            }
        }
    }

    /// Plays the agent's lines up to and including the next `count` of them, leaving the rest for
    /// later, as when a test acts in the middle of the agent's turn.
    pub fn agent_lines(&mut self, conversation: &mut Conversation, count: usize) -> Result<(), String> {
        let mut played = 0;
        while played < count {
            self.sent.extend(conversation.outgoing());
            match self.steps.front() {
                Some(Step::Agent(line)) => {
                    conversation.receive(line);
                    self.steps.pop_front();
                    played += 1;
                }
                Some(Step::Crabsim(pattern)) => {
                    let Some(actual) = self.sent.pop_front() else { return Err(format!("the recording waits for crabsim to send {pattern}")) };
                    matches(pattern, &actual).map_err(|why| format!("crabsim sent {actual}\nwhere the recording has {pattern}:\n{why}"))?;
                    self.steps.pop_front();
                }
                None => return Err("the recording ended".to_string()),
            }
        }
        Ok(())
    }

    /// The whole recording was played, and crabsim sent nothing more.
    pub fn finished(&mut self, conversation: &mut Conversation) -> Result<(), String> {
        self.exchange(conversation)?;
        if let Some(step) = self.steps.front() {
            return Err(format!("the recording still has {} steps, the next {step:?}", self.steps.len()));
        }
        match self.sent.front() {
            Some(extra) => Err(format!("crabsim sent {extra} past the recording's end")),
            None => Ok(()),
        }
    }
}

/// Replays `recording` as the agent over `input` (crabsim's lines) and `output` (the agent's),
/// as the fake agent's process does over its stdio. When crabsim's line doesn't match, or crabsim
/// stops sending before the recording ends, says why.
pub fn serve(recording: &Recording, input: impl Read, mut output: impl Write) -> Result<(), String> {
    let mut lines = BufReader::new(input).lines();
    for step in &recording.steps {
        match step {
            Step::Agent(line) => {
                writeln!(output, "{line}").and_then(|()| output.flush()).map_err(|error| format!("can't write: {error}"))?;
            }
            Step::Crabsim(pattern) => {
                let line = match lines.next() {
                    Some(Ok(line)) => line,
                    _ => return Err(format!("crabsim stopped before sending {pattern}")),
                };
                let actual: Value = serde_json::from_str(&line).map_err(|error| format!("crabsim sent no JSON ({error}): {line}"))?;
                matches(pattern, &actual).map_err(|why| format!("crabsim sent {actual}\nwhere the recording has {pattern}:\n{why}"))?;
            }
        }
    }
    Ok(())
}

/// Lines written to it go to a channel, one message each.
struct ChannelWriter {
    buffer: Vec<u8>,
    sender: Sender<String>,
}

impl Write for ChannelWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        while let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).to_string();
            self.sender.send(line).map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the fake agent ended"))?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A channel's lines read as a stream.
struct ChannelReader {
    receiver: Receiver<String>,
    left: std::io::Cursor<Vec<u8>>,
}

impl Read for ChannelReader {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let read = self.left.read(into)?;
            if read > 0 {
                return Ok(read);
            }
            match self.receiver.recv() {
                Ok(line) => self.left = std::io::Cursor::new(format!("{line}\n").into_bytes()),
                Err(_) => return Ok(0),
            }
        }
    }
}

/// A fake agent replaying a recording on a thread of its own, for a chat on its link.
pub struct FakeAgent {
    result: Arc<Mutex<Option<Result<(), String>>>>,
    done: Receiver<()>,
}

impl FakeAgent {
    /// Starts it, giving the link a chat talks to it on. `waker` is called after each line it
    /// sends, as a real agent's link does.
    pub fn start(recording: Recording, waker: Waker) -> (FakeAgent, Link) {
        let (to_agent, from_crabsim) = channel::<String>();
        let (to_crabsim, incoming) = channel::<Incoming>();
        let result = Arc::new(Mutex::new(None));
        let (finished, done) = channel();
        let kept = result.clone();
        std::thread::spawn(move || {
            struct Lines {
                sender: Sender<Incoming>,
                waker: Waker,
                buffer: Vec<u8>,
            }
            impl Write for Lines {
                fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                    self.buffer.extend_from_slice(bytes);
                    while let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
                        let line: Vec<u8> = self.buffer.drain(..=end).collect();
                        let _ = self.sender.send(Incoming::Line(String::from_utf8_lossy(&line[..line.len() - 1]).to_string()));
                        (self.waker)();
                    }
                    Ok(bytes.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            let reader = ChannelReader { receiver: from_crabsim, left: std::io::Cursor::new(Vec::new()) };
            let served = serve(&recording, reader, Lines { sender: to_crabsim.clone(), waker: waker.clone(), buffer: Vec::new() });
            *kept.lock().expect("never poisoned") = Some(served);
            // It ends, as an agent's process does, once the recording has.
            let _ = to_crabsim.send(Incoming::Closed);
            waker();
            let _ = finished.send(());
        });
        let link = Link::new(Box::new(ChannelWriter { buffer: Vec::new(), sender: to_agent }), incoming);
        (FakeAgent { result, done }, link)
    }

    /// Whether it has played the whole recording, with crabsim's every message matching, or why
    /// not, waiting up to `timeout` for it to end.
    pub fn finished(&self, timeout: Duration) -> Result<(), String> {
        let _ = self.done.recv_timeout(timeout);
        self.result.lock().expect("never poisoned").clone().unwrap_or_else(|| Err("the fake agent is still waiting for crabsim".to_string()))
    }
}
