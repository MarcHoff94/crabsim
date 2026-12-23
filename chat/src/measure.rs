//! What crabsim's operations sent an agent in a recorded session (issue 58): each operation's
//! calls, bytes and largest answer, as a recording made with `--chat-log` holds them, and for
//! `get_status` and `run_scenarios` a replay of what folding, and folding with a cache of what the
//! agent was sent before, would have sent instead. The cache isn't built: this keeps the question
//! open with numbers, for each new trial.
//!
//! Besides crabsim's operations it counts the agent's own tools, each call's input as well as its
//! output, and sums each session up: crabsim's operations, the shell (an `execute` call that isn't
//! one of crabsim's operations, such as Claude Code's Bash, its crabsim commands counted apart)
//! and the agent's other tools.
//!
//! Sizes are the bytes of the text the agent's harness reported for each call. A harness that
//! saved a large answer to a file reports a short note instead, which is counted as sent and
//! marked, with the size the note names.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

/// One call of a tool, as the recording reports its end.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// crabsim's operation, such as `get_status`, or the agent's own tool by its name.
    pub operation: String,
    /// The text the agent was given.
    pub text: String,
    /// The harness saved the answer to a file: the bytes its note names.
    pub saved: Option<usize>,
    /// The session it was made in, counted from 0 in the recording.
    pub session: usize,
    /// The bytes of the input the agent wrote for it, as compact JSON.
    pub input: usize,
    /// Who the call is: one of crabsim's operations, the shell, or another tool of the agent's.
    pub whose: Whose,
}

/// Whose tool a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// One of crabsim's operations, through its MCP server.
    Crabsim,
    /// A shell command, `crabsim` naming whether it runs crabsim's CLI.
    Shell { crabsim: bool },
    /// Any other tool of the agent's own, such as reading a file.
    Agent,
}

/// What is known of a call before it ends.
#[derive(Default)]
struct Begun {
    name: Option<String>,
    crabsim: bool,
    execute: bool,
    input: Option<Value>,
}

impl Call {
    /// The bytes the agent was given.
    pub fn sent(&self) -> usize {
        self.text.len()
    }
}

/// Every call that ended in a recording, in order.
pub fn calls(recording: &str) -> Vec<Call> {
    let mut begun: HashMap<String, Begun> = HashMap::new();
    let mut calls = Vec::new();
    let mut session = 0;
    let mut sessions_begun = 0;
    for line in recording.lines() {
        let Some(json) = line.strip_prefix("-> ").or_else(|| line.strip_prefix("<- ")) else { continue };
        let Ok(message) = serde_json::from_str::<Value>(json) else { continue };
        if message["method"] == "session/new" {
            session = sessions_begun;
            sessions_begun += 1;
        }
        let update = &message["params"]["update"];
        if message["method"] != "session/update" || !matches!(update["sessionUpdate"].as_str(), Some("tool_call" | "tool_call_update")) {
            continue;
        }
        let Some(id) = update["toolCallId"].as_str() else { continue };
        let of = begun.entry(id.to_string()).or_default();
        let named = update["_meta"]["claudeCode"]["toolName"].as_str().or_else(|| update["name"].as_str()).or_else(|| update["title"].as_str());
        if let Some(name) = named.filter(|name| !name.is_empty())
            && of.name.is_none()
        {
            let operation = operation_of(name);
            of.crabsim = operation != name;
            of.name = Some(operation);
        }
        if update["kind"] == "execute" {
            of.execute = true;
        }
        if update["rawInput"].as_object().is_some_and(|input| !input.is_empty()) {
            of.input = Some(update["rawInput"].clone());
        }
        if !matches!(update["status"].as_str(), Some("completed" | "failed")) {
            continue;
        }
        let Some(text) = text_of(update) else { continue };
        let saved = saved_size(&text);
        let Begun { name, crabsim, execute, input } = begun.remove(id).unwrap_or_default();
        let whose = if crabsim {
            Whose::Crabsim
        } else if execute {
            let command = input.as_ref().and_then(|input| input["command"].as_str()).unwrap_or_default();
            Whose::Shell { crabsim: runs_crabsim(command) }
        } else {
            Whose::Agent
        };
        let input = input.map_or(0, |input| compact(&input));
        calls.push(Call { operation: name.unwrap_or_else(|| "unknown".to_string()), text, saved, session, input, whose });
    }
    calls
}

/// crabsim's operation without the prefix a harness gives it: Claude Code's `mcp__crabsim__`,
/// a title's `crabsim: `, Copilot's `crabsim-`.
fn operation_of(name: &str) -> String {
    ["mcp__crabsim__", "crabsim: ", "crabsim-"].iter().find_map(|prefix| name.strip_prefix(prefix)).unwrap_or(name).to_string()
}

/// Whether a shell command runs crabsim's CLI: a word `crabsim` or `crabsim.exe`, or a path or
/// `cargo run` ending in it, as a command, not as a folder.
pub fn runs_crabsim(command: &str) -> bool {
    command.split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | '"' | '\'')).any(|word| {
        let program = word.rsplit(['/', '\\']).next().unwrap_or(word);
        matches!(program, "crabsim" | "crabsim.exe")
    })
}

/// The text a call ended with: its raw output, or its content's text.
fn text_of(update: &Value) -> Option<String> {
    match &update["rawOutput"] {
        Value::String(text) => return Some(text.clone()),
        Value::Object(output) if output.get("content").is_some_and(Value::is_string) => return output["content"].as_str().map(str::to_string),
        Value::Null => {}
        other => return Some(other.to_string()),
    }
    let texts: Vec<&str> = update["content"].as_array()?.iter().filter_map(|block| block["content"]["text"].as_str()).collect();
    (!texts.is_empty()).then(|| texts.concat())
}

/// The size a harness's note says it saved to a file, such as "Output too large (57.7KB)".
fn saved_size(text: &str) -> Option<usize> {
    if !(text.starts_with("<persisted-output>") || text.starts_with("Output too large")) {
        return None;
    }
    let at = text.find("KB")?;
    let number: String = text[..at].trim_end().chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<Vec<_>>().into_iter().rev().collect();
    number.parse::<f64>().ok().map(|kb| (kb * 1000.0) as usize)
}

/// An operation's calls in a recording.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    pub calls: usize,
    /// Bytes given to the agent, added up.
    pub sent: usize,
    pub largest: usize,
    /// Bytes of the inputs the agent wrote, added up.
    pub input: usize,
    /// Calls whose answer the harness saved to a file, and the bytes its notes name.
    pub saved_calls: usize,
    pub saved: usize,
}

/// Each operation's calls, the most sent first.
pub fn by_operation(calls: &[Call]) -> Vec<(String, Usage)> {
    let mut usage: BTreeMap<String, Usage> = BTreeMap::new();
    for call in calls {
        let of = usage.entry(call.operation.clone()).or_default();
        of.calls += 1;
        of.sent += call.sent();
        of.largest = of.largest.max(call.sent());
        of.input += call.input;
        if let Some(saved) = call.saved {
            of.saved_calls += 1;
            of.saved += saved;
        }
    }
    let mut usage: Vec<(String, Usage)> = usage.into_iter().collect();
    usage.sort_by(|(a, x), (b, y)| y.sent.cmp(&x.sent).then(a.cmp(b)));
    usage
}

/// A session's calls summed up by whose they are.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub crabsim: Usage,
    /// Shell commands running crabsim's CLI.
    pub shell_crabsim: Usage,
    /// Every other shell command.
    pub shell: Usage,
    pub agent: Usage,
}

/// Each session's calls summed up, in the order the recording begins them.
pub fn by_session(calls: &[Call]) -> Vec<Session> {
    let mut sessions: Vec<Session> = Vec::new();
    for call in calls {
        if sessions.len() <= call.session {
            sessions.resize(call.session + 1, Session::default());
        }
        let session = &mut sessions[call.session];
        let of = match call.whose {
            Whose::Crabsim => &mut session.crabsim,
            Whose::Shell { crabsim: true } => &mut session.shell_crabsim,
            Whose::Shell { crabsim: false } => &mut session.shell,
            Whose::Agent => &mut session.agent,
        };
        of.calls += 1;
        of.sent += call.sent();
        of.largest = of.largest.max(call.sent());
        of.input += call.input;
        if let Some(saved) = call.saved {
            of.saved_calls += 1;
            of.saved += saved;
        }
    }
    sessions
}

/// One status an agent was given, replayed.
#[derive(Debug, Clone, PartialEq)]
pub struct Replayed {
    pub operation: String,
    /// The bytes it was given.
    pub sent: usize,
    /// What folding would have sent: finished requests and met agreed lines one line each.
    pub folded: usize,
    /// What folding would have sent with a cache: besides, every item the same as in the status
    /// given before in the same session one line each.
    pub cached: usize,
}

/// The operations whose answer has a status in it, `check_stage` in recordings from before
/// scenarios (ADR 0043).
const CHECKING: [&str; 2] = ["run_scenarios", "check_stage"];

/// Every `get_status` and `run_scenarios` that gave a status, replayed.
pub fn replay(calls: &[Call]) -> Vec<Replayed> {
    let mut before: Option<(usize, HashMap<String, Value>)> = None;
    let mut replayed = Vec::new();
    for call in calls.iter().filter(|call| call.operation == "get_status" || CHECKING.contains(&call.operation.as_str())) {
        let Ok(output) = serde_json::from_str::<Value>(&call.text) else { continue };
        let status = if CHECKING.contains(&call.operation.as_str()) { &output["status"] } else { &output };
        if !status.is_object() {
            continue;
        }
        let wrapper = compact(&output) - compact(status);
        let folded = fold(status, None);
        let earlier = before.as_ref().filter(|(session, _)| *session == call.session).map(|(_, items)| items);
        let cached = fold(status, earlier);
        replayed.push(Replayed { operation: call.operation.clone(), sent: call.sent(), folded: wrapper + compact(&folded), cached: wrapper + compact(&cached) });
        before = Some((call.session, items(status)));
    }
    replayed
}

fn compact(value: &Value) -> usize {
    value.to_string().len()
}

/// A status's requests and agreed lines given whole, by id.
fn items(status: &Value) -> HashMap<String, Value> {
    ["requests", "expectations"].iter().flat_map(|list| status[*list].as_array().into_iter().flatten()).filter_map(|item| Some((item["id"].as_str()?.to_string(), item.clone()))).collect()
}

/// A status as crabsim folds it, and with `earlier`, every item the same as there one line too.
fn fold(status: &Value, earlier: Option<&HashMap<String, Value>>) -> Value {
    let unchanged = |item: &Value| earlier.is_some_and(|earlier| item["id"].as_str().and_then(|id| earlier.get(id)) == Some(item));
    let mut folded: Map<String, Value> = status.as_object().cloned().unwrap_or_default();
    for (list, into, finished, line) in [
        ("requests", "folded_requests", (|request: &Value| request["state"] != "waiting") as fn(&Value) -> bool, request_line as fn(&Value) -> String),
        ("expectations", "folded_expectations", |line: &Value| {
            let cannot = |of: &Value| of.get("cannot_be_met").is_some();
            line["verdict"] == "met" && !cannot(line) && !line["scenarios"].as_array().is_some_and(|judged| judged.iter().any(cannot))
        }, expectation_line),
    ] {
        let mut whole = Vec::new();
        let mut lines: Vec<Value> = status[into].as_array().cloned().unwrap_or_default();
        for item in status[list].as_array().into_iter().flatten() {
            if finished(item) || unchanged(item) {
                lines.push(Value::String(line(item)));
            } else {
                whole.push(item.clone());
            }
        }
        folded.insert(list.to_string(), Value::Array(whole));
        if !lines.is_empty() {
            folded.insert(into.to_string(), Value::Array(lines));
        }
    }
    Value::Object(folded)
}

fn words(list: &Value) -> String {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
}

/// A request in one line, as crabsim folds it.
fn request_line(request: &Value) -> String {
    let mut line = format!("{}: {}", request["id"].as_str().unwrap_or_default(), request["state"].as_str().unwrap_or_default().replace('_', " "));
    if request["superseded_by"].is_array() {
        line += &format!(" by {}", words(&request["superseded_by"]));
    }
    if request["lines"].is_array() {
        line += &format!(", lines {}", words(&request["lines"]));
    }
    line
}

/// An agreed line in one line, as crabsim folds it; one from before scenarios with its one verdict.
fn expectation_line(line: &Value) -> String {
    let judged = |of: &Value| format!("{}{}", of["verdict"].as_str().unwrap_or("not checked"), of["scenario"].as_str().map(|name| format!(" in \"{name}\"")).unwrap_or_default());
    let found = |of: &Value| of["found"].as_str().map(|found| format!(": {found}")).unwrap_or_default();
    let each: Vec<String> = match line["scenarios"].as_array() {
        Some(scenarios) => scenarios.iter().map(|of| judged(of) + &found(of)).collect(),
        None => vec![judged(line) + &found(line)],
    };
    format!("{}: {}; {}", line["id"].as_str().unwrap_or_default(), line["text"].as_str().unwrap_or_default(), each.join(", "))
}

/// A recording's report: each operation's calls, then the statuses replayed.
pub fn report(recording: &str) -> String {
    let calls = calls(recording);
    let kb = |bytes: usize| format!("{:.1} KB", bytes as f64 / 1000.0);
    let total: usize = calls.iter().map(Call::sent).sum();
    let inputs: usize = calls.iter().map(|call| call.input).sum();
    let mut text = format!("{} calls, {} sent, {} of inputs written\n\n", calls.len(), kb(total), kb(inputs));
    text += &format!("{:<24} {:>5} {:>10} {:>10} {:>10}  {}\n", "Operation or tool", "Calls", "Sent", "Largest", "Inputs", "Saved to a file");
    for (operation, usage) in by_operation(&calls) {
        let saved = if usage.saved_calls > 0 { format!("{} of them, {}", usage.saved_calls, kb(usage.saved)) } else { String::new() };
        text += &format!("{operation:<24} {:>5} {:>10} {:>10} {:>10}  {saved}\n", usage.calls, kb(usage.sent), kb(usage.largest), kb(usage.input));
    }
    let sessions = by_session(&calls);
    if !sessions.is_empty() {
        text += &format!("\n{:<25} {:>5} {:>10} {:>10}\n", "By session", "Calls", "Sent", "Inputs");
        for (number, session) in sessions.iter().enumerate() {
            text += &format!("Session {}\n", number + 1);
            for (whose, usage) in [("crabsim's operations", &session.crabsim), ("shell, crabsim's CLI", &session.shell_crabsim), ("shell, other", &session.shell), ("the agent's other tools", &session.agent)] {
                if usage.calls > 0 {
                    text += &format!("  {whose:<23} {:>5} {:>10} {:>10}\n", usage.calls, kb(usage.sent), kb(usage.input));
                }
            }
        }
    }
    let replayed = replay(&calls);
    if !replayed.is_empty() {
        let [sent, folded, cached] = [|r: &Replayed| r.sent, |r: &Replayed| r.folded, |r: &Replayed| r.cached].map(|of| replayed.iter().map(of).sum::<usize>());
        text += &format!(
            "\nget_status and run_scenarios, {} statuses: {} sent; folded {}; folded with a cache of the status before in the same session {}\n",
            replayed.len(),
            kb(sent),
            kb(folded),
            kb(cached)
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(id: &str, name: &str, output: Value) -> String {
        let begun = serde_json::json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call", "toolCallId": id, "_meta": { "claudeCode": { "toolName": name } }, "status": "pending" } } });
        let ended = serde_json::json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "rawOutput": output.to_string() } } });
        format!("<- {begun}\n<- {ended}\n")
    }

    /// A shell call as Claude Code's adapter reports it: begun with an empty input, given its
    /// command in an update, then ended with its output.
    fn shell(id: &str, command: &str, output: &str) -> String {
        let begun = serde_json::json!({ "method": "session/update", "params": { "update": { "_meta": { "claudeCode": { "toolName": "Bash" } }, "sessionUpdate": "tool_call", "toolCallId": id, "name": "Bash", "rawInput": {}, "status": "pending", "title": "Terminal", "kind": "execute" } } });
        let given = serde_json::json!({ "method": "session/update", "params": { "update": { "_meta": { "claudeCode": { "toolName": "Bash" } }, "sessionUpdate": "tool_call_update", "toolCallId": id, "rawInput": { "command": command }, "title": command, "kind": "execute" } } });
        let ended = serde_json::json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "rawOutput": output } } });
        format!("<- {begun}\n<- {given}\n<- {ended}\n")
    }

    #[test]
    fn shell_calls_and_inputs_are_counted_by_session() {
        let read = serde_json::json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call", "toolCallId": "4", "_meta": { "claudeCode": { "toolName": "Read" } }, "rawInput": { "file_path": "line.json" }, "kind": "read", "status": "pending" } } });
        let read_ended = serde_json::json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call_update", "toolCallId": "4", "status": "completed", "rawOutput": "{}" } } });
        let recording = format!(
            "-> {new}\n{}{}<- {read}\n<- {read_ended}\n-> {new}\n{}",
            shell("1", "cd models && crabsim status line.json", "stage: draft"),
            shell("2", "python3 make_model.py > drafts/line.json", "written 40 objects, and a long story about them"),
            shell("3", "C:\\crabsim\\target\\release\\crabsim.exe call get_status '{}'", "{}"),
            new = serde_json::json!({ "method": "session/new" })
        );
        let calls = calls(&recording);
        assert_eq!(calls.iter().map(|call| call.whose).collect::<Vec<_>>(), [Whose::Shell { crabsim: true }, Whose::Shell { crabsim: false }, Whose::Agent, Whose::Shell { crabsim: true }]);
        assert_eq!(calls[0].input, serde_json::json!({ "command": "cd models && crabsim status line.json" }).to_string().len());
        assert_eq!(calls[2].input, serde_json::json!({ "file_path": "line.json" }).to_string().len());
        let sessions = by_session(&calls);
        assert_eq!(sessions.len(), 2);
        assert_eq!((sessions[0].shell_crabsim.calls, sessions[0].shell.calls, sessions[0].agent.calls), (1, 1, 1));
        assert_eq!(sessions[0].shell.sent, "written 40 objects, and a long story about them".len());
        assert_eq!(sessions[1].shell_crabsim.calls, 1);
        let report = report(&recording);
        assert!(report.contains("Session 2"), "{report}");
        assert!(report.contains("shell, crabsim's CLI"), "{report}");
        assert!(!runs_crabsim("ls crabsim-models/"), "a folder isn't crabsim's CLI");
        assert!(runs_crabsim("cargo run --release --bin crabsim -- status line.json"));
    }

    #[test]
    fn calls_are_counted_by_operation_and_statuses_replayed() {
        let waiting = serde_json::json!({ "id": "r2", "state": "waiting", "drafts": [{ "id": "a", "text": "Out.mus_in since start >= 9000" }] });
        let met = serde_json::json!({ "id": "r1", "state": "met", "lines": ["e1"], "words": "ship enough, and a good deal more words than one line holds" });
        let line = serde_json::json!({ "id": "e1", "text": "Out.mus_in since start >= 8000", "verdict": "met", "found": "8639", "current": true });
        let status = serde_json::json!({ "path": "line.json", "requests": [met, waiting], "expectations": [line], "next": "answer r2" });
        let recording = format!(
            "-> {}\n{}{}{}",
            serde_json::json!({ "method": "session/new" }),
            update("1", "mcp__crabsim__get_status", status.clone()),
            update("2", "mcp__crabsim__run_scenarios", serde_json::json!({ "runs": [{ "scenario": "With breakdowns", "run": "run-1" }], "started": ["With breakdowns"], "status": status })),
            update("3", "Grep", serde_json::json!("demo.json:1"))
        );
        let calls = calls(&recording);
        assert_eq!(calls.iter().map(|call| call.operation.as_str()).collect::<Vec<_>>(), ["get_status", "run_scenarios", "Grep"]);
        let usage = by_operation(&calls);
        assert_eq!(usage[0].0, "run_scenarios");
        let replayed = replay(&calls);
        let folded = fold(&status, None);
        assert_eq!(folded["folded_requests"], serde_json::json!(["r1: met, lines e1"]));
        assert_eq!(folded["folded_expectations"], serde_json::json!(["e1: Out.mus_in since start >= 8000; met: 8639"]));
        assert_eq!(folded["requests"].as_array().unwrap().len(), 1, "the waiting request stays whole");
        assert!(replayed[0].folded < replayed[0].sent);
        assert_eq!(replayed[0].cached, replayed[0].folded, "nothing was given before");
        assert!(replayed[1].cached < replayed[1].folded, "the waiting request is the same as before");
    }

    #[test]
    fn a_note_of_an_answer_saved_to_a_file_names_its_size() {
        assert_eq!(saved_size("<persisted-output>\nOutput too large (57.7KB). Full output saved to: x"), Some(57_700));
        assert_eq!(saved_size("Output too large to read at once (61.3 KB). Saved to: y"), Some(61_300));
        assert_eq!(saved_size("{\"text\": \"57 KB\"}"), None);
    }
}
