//! What crabsim's operations sent an agent in a recorded session (issue 58): each operation's
//! calls, bytes and largest answer, as a recording made with `--chat-log` holds them, and for
//! `get_status` and `check_stage` a replay of what folding, and folding with a cache of what the
//! agent was sent before, would have sent instead. The cache isn't built: this keeps the question
//! open with numbers, for each new trial.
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
}

impl Call {
    /// The bytes the agent was given.
    pub fn sent(&self) -> usize {
        self.text.len()
    }
}

/// Every call that ended in a recording, in order.
pub fn calls(recording: &str) -> Vec<Call> {
    let mut names: HashMap<String, String> = HashMap::new();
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
        let named = update["_meta"]["claudeCode"]["toolName"].as_str().or_else(|| update["name"].as_str()).or_else(|| update["title"].as_str());
        if let Some(name) = named.filter(|name| !name.is_empty()) {
            names.entry(id.to_string()).or_insert_with(|| operation_of(name));
        }
        if !matches!(update["status"].as_str(), Some("completed" | "failed")) {
            continue;
        }
        let Some(text) = text_of(update) else { continue };
        let saved = saved_size(&text);
        calls.push(Call { operation: names.get(id).cloned().unwrap_or_else(|| "unknown".to_string()), text, saved, session });
    }
    calls
}

/// crabsim's operation without the prefix a harness gives it: Claude Code's `mcp__crabsim__`,
/// a title's `crabsim: `, Copilot's `crabsim-`.
fn operation_of(name: &str) -> String {
    ["mcp__crabsim__", "crabsim: ", "crabsim-"].iter().find_map(|prefix| name.strip_prefix(prefix)).unwrap_or(name).to_string()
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
        if let Some(saved) = call.saved {
            of.saved_calls += 1;
            of.saved += saved;
        }
    }
    let mut usage: Vec<(String, Usage)> = usage.into_iter().collect();
    usage.sort_by(|(a, x), (b, y)| y.sent.cmp(&x.sent).then(a.cmp(b)));
    usage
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

/// Every `get_status` and `check_stage` that gave a status, replayed.
pub fn replay(calls: &[Call]) -> Vec<Replayed> {
    let mut before: Option<(usize, HashMap<String, Value>)> = None;
    let mut replayed = Vec::new();
    for call in calls.iter().filter(|call| matches!(call.operation.as_str(), "get_status" | "check_stage")) {
        let Ok(output) = serde_json::from_str::<Value>(&call.text) else { continue };
        let status = if call.operation == "check_stage" { &output["status"] } else { &output };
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
        ("expectations", "folded_expectations", |line: &Value| line["verdict"] == "met" && line.get("cannot_be_met").is_none(), expectation_line),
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

/// An agreed line in one line, as crabsim folds it.
fn expectation_line(line: &Value) -> String {
    let mut text = format!("{}: {};", line["id"].as_str().unwrap_or_default(), line["text"].as_str().unwrap_or_default());
    if line["stage"] == "validation" {
        text += " validation,";
    }
    text += &format!(" {}", line["verdict"].as_str().unwrap_or("not checked"));
    if let Some(found) = line["found"].as_str() {
        text += &format!(": {found}");
    }
    text
}

/// A recording's report: each operation's calls, then the statuses replayed.
pub fn report(recording: &str) -> String {
    let calls = calls(recording);
    let kb = |bytes: usize| format!("{:.1} KB", bytes as f64 / 1000.0);
    let total: usize = calls.iter().map(Call::sent).sum();
    let mut text = format!("{} calls, {} sent\n\n", calls.len(), kb(total));
    text += &format!("{:<24} {:>5} {:>10} {:>10}  {}\n", "Operation", "Calls", "Sent", "Largest", "Saved to a file");
    for (operation, usage) in by_operation(&calls) {
        let saved = if usage.saved_calls > 0 { format!("{} of them, {}", usage.saved_calls, kb(usage.saved)) } else { String::new() };
        text += &format!("{operation:<24} {:>5} {:>10} {:>10}  {saved}\n", usage.calls, kb(usage.sent), kb(usage.largest));
    }
    let replayed = replay(&calls);
    if !replayed.is_empty() {
        let [sent, folded, cached] = [|r: &Replayed| r.sent, |r: &Replayed| r.folded, |r: &Replayed| r.cached].map(|of| replayed.iter().map(of).sum::<usize>());
        text += &format!(
            "\nget_status and check_stage, {} statuses: {} sent; folded {}; folded with a cache of the status before in the same session {}\n",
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
            update("2", "mcp__crabsim__check_stage", serde_json::json!({ "runs": ["run-1"], "started": true, "status": status })),
            update("3", "Grep", serde_json::json!("demo.json:1"))
        );
        let calls = calls(&recording);
        assert_eq!(calls.iter().map(|call| call.operation.as_str()).collect::<Vec<_>>(), ["get_status", "check_stage", "Grep"]);
        let usage = by_operation(&calls);
        assert_eq!(usage[0].0, "check_stage");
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
