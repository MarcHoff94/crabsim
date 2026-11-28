//! Where the open model stands, as the Status tab shows it (ADR 0030): its stage, each stage's
//! latest check, the requests with their drafts and what was said, every agreed expectation with
//! its verdict, and the next step, read with `get_status`. The user answers a waiting request
//! here, accepting it, asking for changes or declining it, and checks a stage. Plain Rust with no
//! egui types, so it is tested without a window.

use serde_json::Value;

/// A stage's latest check.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StageCheck {
    pub passed: bool,
    /// The check was of the model as it is now.
    pub current: bool,
    /// Runs of a check still going.
    pub running: Vec<String>,
    /// Such as "met by run-4, not checked since change 12".
    pub summary: String,
}

/// An answer or a note in a request's thread.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaidLine {
    pub at: String,
    /// `user`, or the agent's name.
    pub by: String,
    /// accept, ask_for_changes or decline, or none for a note of what changed.
    pub answer: Option<String>,
    pub comment: Option<String>,
}

impl SaidLine {
    /// As the tab words it, such as "user asked for changes: 160/h".
    pub fn text(&self) -> String {
        let said = match self.answer.as_deref() {
            Some("accept") => "accepted",
            Some("ask_for_changes") => "asked for changes",
            Some("decline") => "declined",
            _ => "changed",
        };
        match &self.comment {
            Some(comment) if self.answer.is_some() => format!("{} {said}: {comment}", self.by),
            Some(comment) => format!("{}: {comment}", self.by),
            None => format!("{} {said}", self.by),
        }
    }
}

/// A request as the tab shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RequestLine {
    pub id: String,
    /// The user's own words, when the user asked for it.
    pub words: Option<String>,
    /// Why, when it is an agent's own suggestion.
    pub reason: Option<String>,
    pub agent: Option<String>,
    pub restatement: Option<String>,
    /// waiting, declined, superseded, met, broken or not_met_yet.
    pub state: String,
    /// While waiting: user or agent.
    pub waiting_for: Option<String>,
    /// Its draft lines.
    pub drafts: Vec<ExpectationLine>,
    /// The agreed lines it removes, by id.
    pub removes: Vec<String>,
    /// Once accepted, the agreed lines that came from it.
    pub lines: Vec<String>,
    pub superseded_by: Vec<String>,
    pub thread: Vec<SaidLine>,
}

impl RequestLine {
    /// It waits for the user's answer.
    pub fn awaits_user(&self) -> bool {
        self.waiting_for.as_deref() == Some("user")
    }

    /// Declined or superseded: the tab folds those away.
    pub fn folded(&self) -> bool {
        matches!(self.state.as_str(), "declined" | "superseded")
    }

    /// Where it stands, as the tab words it, such as "waiting for your answer".
    pub fn state_text(&self) -> String {
        match (self.state.as_str(), self.waiting_for.as_deref()) {
            ("waiting", Some("user")) => "waiting for your answer".to_string(),
            ("waiting", _) => "waiting for its agent to work in your changes".to_string(),
            ("superseded", _) => format!("superseded by {}", self.superseded_by.join(", ")),
            ("not_met_yet", _) => "accepted, not met yet".to_string(),
            ("met" | "broken", _) => format!("accepted, {}", self.state),
            (state, _) => state.to_string(),
        }
    }

    /// The user's words in quotes, or the agent's own suggestion with its reason.
    pub fn origin(&self) -> String {
        match (&self.words, &self.reason) {
            (Some(words), _) => format!("\"{words}\""),
            (None, Some(reason)) => format!("{}'s own suggestion: {reason}", self.agent.as_deref().unwrap_or("an agent")),
            (None, None) => String::new(),
        }
    }
}

/// An agreed expectation or a draft line, as the tab shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExpectationLine {
    pub id: String,
    pub text: String,
    /// verification or validation.
    pub stage: String,
    /// met, not_met, undecided or error, from its stage's latest check.
    pub verdict: Option<String>,
    /// The verdict is of the model as it is now.
    pub current: bool,
    pub found: Option<String>,
    pub note: Option<String>,
    /// Why crabsim works out without a run that it can't be met, or contradicts another.
    pub cannot_be_met: Option<String>,
    /// Where it comes from; for a reference figure, where it was measured.
    pub source: Option<String>,
    /// An agreed line's request, none for the user's own.
    pub request: Option<String>,
    /// A draft's agreed line it replaces.
    pub replaces: Option<String>,
}

impl ExpectationLine {
    /// Its verdict as the tab words it.
    pub fn verdict_text(&self) -> String {
        match (&self.verdict, self.current) {
            (None, _) => "unchecked".to_string(),
            (Some(verdict), true) => verdict.replace('_', " "),
            (Some(verdict), false) => format!("{} before a change", verdict.replace('_', " ")),
        }
    }

    fn from_json(line: &Value) -> ExpectationLine {
        ExpectationLine {
            id: text(&line["id"]),
            text: text(&line["text"]),
            stage: text(&line["stage"]),
            verdict: optional(&line["verdict"]),
            current: line["current"] == true,
            found: optional(&line["found"]),
            note: optional(&line["note"]),
            cannot_be_met: optional(&line["cannot_be_met"]),
            source: optional(&line["source"]),
            request: optional(&line["request"]),
            replaces: optional(&line["replaces"]),
        }
    }
}

/// Where the open model stands.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// draft, verified or validated.
    pub stage: String,
    pub verification: StageCheck,
    pub validation: StageCheck,
    pub requests: Vec<RequestLine>,
    /// The agreed expectations.
    pub expectations: Vec<ExpectationLine>,
    pub next: String,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn texts(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn optional(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

impl Status {
    /// From `get_status`'s output.
    pub fn from_json(status: &Value) -> Status {
        let check = |check: &Value| StageCheck { passed: check["passed"] == true, current: check["current"] == true, running: texts(&check["running"]), summary: text(&check["summary"]) };
        Status {
            stage: text(&status["stage"]),
            verification: check(&status["verification"]),
            validation: check(&status["validation"]),
            requests: status["requests"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|request| RequestLine {
                    id: text(&request["id"]),
                    words: optional(&request["words"]),
                    reason: optional(&request["reason"]),
                    agent: optional(&request["agent"]),
                    restatement: optional(&request["restatement"]),
                    state: text(&request["state"]),
                    waiting_for: optional(&request["waiting_for"]),
                    drafts: request["drafts"].as_array().into_iter().flatten().map(ExpectationLine::from_json).collect(),
                    removes: texts(&request["removes"]),
                    lines: texts(&request["lines"]),
                    superseded_by: texts(&request["superseded_by"]),
                    thread: request["thread"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|said| SaidLine { at: text(&said["at"]), by: text(&said["by"]), answer: optional(&said["answer"]), comment: optional(&said["comment"]) })
                        .collect(),
                })
                .collect(),
            expectations: status["expectations"].as_array().into_iter().flatten().map(ExpectationLine::from_json).collect(),
            next: text(&status["next"]),
        }
    }

    /// A check is going, so the tab reads the status again until it ends.
    pub fn checking(&self) -> bool {
        !self.verification.running.is_empty() || !self.validation.running.is_empty()
    }

    /// The requests waiting for the user's answer, by id.
    pub fn to_answer(&self) -> Vec<String> {
        self.requests.iter().filter(|request| request.awaits_user()).map(|request| request.id.clone()).collect()
    }

    /// The agreed expectations that came from a request, as the tab shows them under it.
    pub fn expectations_of(&self, request: &RequestLine) -> Vec<&ExpectationLine> {
        self.expectations.iter().filter(|expectation| expectation.request.as_deref() == Some(request.id.as_str())).collect()
    }

    /// The agreed expectations no request brought, the user's own.
    pub fn unrequested(&self) -> Vec<&ExpectationLine> {
        self.expectations.iter().filter(|expectation| expectation.request.is_none()).collect()
    }

    /// Whether the model has lines at `stage`, agreed or drafts of a waiting request, so it can
    /// be checked.
    pub fn has_stage(&self, stage: &str) -> bool {
        self.expectations.iter().any(|expectation| expectation.stage == stage)
            || self.requests.iter().filter(|request| request.state == "waiting").flat_map(|request| &request.drafts).any(|draft| draft.stage == stage)
    }
}
