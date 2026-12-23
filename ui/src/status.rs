//! Where the open model stands, as the Status window shows it (ADR 0030, spec issue 172, PR 4):
//! its stage, each stage's check settings and latest check, the next step worded for the user,
//! the requests waiting for the user as cards, the agreed lines grouped by stage with what is not
//! met first, the user's own lines, and the requests that stand or were set aside, read with
//! `get_status`. The user answers a waiting request here, changes or removes its drafts, adds,
//! changes and removes lines of their own, changes a stage's check settings, checks a stage and
//! removes requests. Plain Rust with no egui types, so it is tested without a window.

use crate::shared_libraries::{AcceptedWith, RequestChoices};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// How a check runs: its length after the warm-up, the warm-up and how many observations, as
/// crabsim writes times.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CheckSettings {
    pub length: String,
    pub warm_up: String,
    pub observations: u32,
}

impl CheckSettings {
    fn from_json(settings: &Value) -> CheckSettings {
        CheckSettings { length: text(&settings["length"]), warm_up: text(&settings["warm_up"]), observations: settings["observations"].as_u64().map_or(0, |count| count as u32) }
    }

    /// In words, such as "a day after a 2 h warm-up, 1 observation".
    pub fn words(&self) -> String {
        let observations = if self.observations == 1 { "1 observation".to_string() } else { format!("{} observations", self.observations) };
        let warm_up = crabsim::time::parse_time(&self.warm_up).filter(|warm_up| warm_up.as_millis() > 0);
        match warm_up {
            Some(warm_up) => format!("{} after a {} warm-up, {observations}", length_words(&self.length), duration_words(warm_up.as_millis(), true)),
            None => format!("{}, {observations}", length_words(&self.length)),
        }
    }
}

/// A length of time as `CheckSettings::words` says it, such as "a day" or "8 h".
fn length_words(length: &str) -> String {
    crabsim::time::parse_time(length).map_or_else(|| length.to_string(), |length| duration_words(length.as_millis(), false))
}

/// `millis` in words: whole days as "a day" or "7 days", then hours, minutes and seconds with
/// their units, such as "1 day 2 h" or "90 s". `short` writes a day as "1 day" rather than "a
/// day", for "a 1 day warm-up".
fn duration_words(millis: u64, short: bool) -> String {
    const DAY: u64 = 86_400_000;
    if millis == DAY && !short {
        return "a day".to_string();
    }
    let mut parts = Vec::new();
    let mut rest = millis;
    for (unit, size) in [("day", DAY), ("h", 3_600_000), ("min", 60_000)] {
        let count = rest / size;
        rest %= size;
        match (unit, count) {
            (_, 0) => {}
            ("day", 1) => parts.push("1 day".to_string()),
            ("day", days) => parts.push(format!("{days} days")),
            (unit, count) => parts.push(format!("{count} {unit}")),
        }
    }
    if rest > 0 || parts.is_empty() {
        let seconds = rest as f64 / 1000.0;
        parts.push(if seconds.fract() == 0.0 { format!("{seconds:.0} s") } else { format!("{seconds} s") });
    }
    parts.join(" ")
}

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
    /// The runs of the latest finished check.
    pub runs: Vec<String>,
    /// When the latest check ended, UTC.
    pub checked_at: Option<String>,
    /// How the stage's checks run, where a line doesn't say otherwise.
    pub settings: CheckSettings,
    /// crabsim's own notes on the latest check, never verdicts: gridlocks (spec issue 253).
    pub findings: Vec<FindingLine>,
}

/// A finding of a check as the Status window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FindingLine {
    /// What was found: `gridlock`, or `timer`, user code's timer firing often for the model's
    /// events.
    pub kind: String,
    /// A gridlock's objects in the cycle, each waiting for the next.
    pub objects: Vec<String>,
    /// crabsim's sentence about it.
    pub says: String,
}

impl FindingLine {
    pub fn from_json(finding: &Value) -> FindingLine {
        FindingLine { kind: text(&finding["kind"]), objects: texts(&finding["objects"]), says: text(&finding["says"]) }
    }

    pub fn is_gridlock(&self) -> bool {
        self.kind == "gridlock"
    }

    /// The word the window puts before its sentence.
    pub fn label(&self) -> &'static str {
        match self.kind.as_str() {
            "timer" => "Timer:",
            "gridlock" => "Gridlock:",
            _ => "Note:",
        }
    }

    /// What its label says when hovered, if crabsim knows the kind.
    pub fn hover(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "timer" => Some(TIMER_HOVER),
            "gridlock" => Some(GRIDLOCK_HOVER),
            _ => None,
        }
    }
}

/// A gridlock's label, hovered.
pub const GRIDLOCK_HOVER: &str = "crabsim's own note, not a verdict: these objects are each blocked by the next in a cycle, all full and none interrupted, so nothing in it can move again. Such as two flows through shared cross conveyors. A buffer in the cycle, or keeping the flows apart, frees it.";
/// A timer's label, hovered.
pub const TIMER_HOVER: &str = "crabsim's own note, not a verdict: this function of the model's code was called back by its timer more than once for every 200 of the model's other events, as code that keeps looking whether something changed is. Acting in a hook where it changes is usually much faster; the Performance window shows what it costs.";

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
    /// As the window words it, such as "user asked for changes: 160/h".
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

/// A request as the window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RequestLine {
    pub id: String,
    /// The user's own words, when the user asked for it.
    pub words: Option<String>,
    /// Why, when it is an agent's own suggestion.
    pub reason: Option<String>,
    pub agent: Option<String>,
    pub restatement: Option<String>,
    /// What it asks of the libraries, worded: publishing one, using one, the right to edit one or
    /// importing them.
    pub library: Option<String>,
    /// The choices that comes with, which the user may change before accepting (ADR 0040), once
    /// the workspace has worked them out.
    pub choices: Option<RequestChoices>,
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

/// How long a request's words are on its one line in a list, in characters.
const SHORT_WORDS: usize = 60;

impl RequestLine {
    /// It waits for the user's answer.
    pub fn awaits_user(&self) -> bool {
        self.waiting_for.as_deref() == Some("user")
    }

    /// Declined or superseded: the window lists those apart, folded away.
    pub fn folded(&self) -> bool {
        matches!(self.state.as_str(), "declined" | "superseded")
    }

    /// Accepted, and not superseded: met, broken or not met yet.
    pub fn stands(&self) -> bool {
        matches!(self.state.as_str(), "met" | "broken" | "not_met_yet")
    }

    /// Where it stands, as the window words it, such as "waiting for your answer".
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

    /// Its words or reason cut short for its one line in a list.
    pub fn short(&self) -> String {
        let whole = match (&self.words, &self.reason) {
            (Some(words), _) => format!("\"{words}\""),
            (None, Some(reason)) => reason.clone(),
            (None, None) => String::new(),
        };
        if whole.chars().count() <= SHORT_WORDS {
            return whole;
        }
        let cut: String = whole.chars().take(SHORT_WORDS - 1).collect();
        format!("{}…", cut.trim_end())
    }

    /// The lines it gave, by id: its agreed lines once accepted, else its drafts, and what it removes.
    pub fn gave(&self) -> String {
        let mut gave: Vec<String> = if self.stands() { self.lines.clone() } else { self.drafts.iter().map(|draft| draft.id.clone()).collect() };
        gave.extend(self.removes.iter().map(|out| format!("removes {out}")));
        gave.join(", ")
    }
}

/// Where a limit was first broken.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Violation {
    pub observation: u64,
    pub time: String,
    pub object: String,
    pub mu: u64,
    pub value: Option<String>,
    pub class: Option<String>,
    pub step: Option<String>,
}

impl Violation {
    /// In words, such as "first broken at 00:00:08 in observation 1, at Out, by MU 1, at 00:00:08".
    pub fn text(&self) -> String {
        let mut text = format!("first broken at {} in observation {}, at {}, by MU {}", self.time, self.observation, self.object, self.mu);
        if let Some(value) = &self.value {
            text += &format!(", reaching {value}");
        }
        if let Some(class) = &self.class {
            text += &format!(", of class {class}");
        }
        if let Some(step) = &self.step {
            text += &format!(", its step {step}");
        }
        text
    }
}

/// An agreed expectation or a draft line, as the window shows it.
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
    pub assumptions: Option<String>,
    /// Its own check settings, where they differ from its stage's.
    pub settings: Option<CheckSettings>,
    /// The run that judged it.
    pub run: Option<String>,
    pub ci95: Option<[String; 2]>,
    pub band: Option<[String; 2]>,
    pub violation: Option<Violation>,
    /// An agreed line's request, none for the user's own.
    pub request: Option<String>,
    /// A draft's agreed line it replaces.
    pub replaces: Option<String>,
}

/// Where a line stands among its stage's, the order the window lists them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    NotMet,
    Undecided,
    NotChecked,
    Met,
}

impl ExpectationLine {
    /// Its verdict as the window words it.
    pub fn verdict_text(&self) -> String {
        match (&self.verdict, self.current) {
            (None, _) => "unchecked".to_string(),
            (Some(verdict), true) => verdict.replace('_', " "),
            (Some(verdict), false) => format!("{} before a change", verdict.replace('_', " ")),
        }
    }

    /// Not met first, then undecided, not checked as the model is now, met.
    pub fn rank(&self) -> Rank {
        match (self.verdict.as_deref(), self.current) {
            (_, false) | (None, _) => Rank::NotChecked,
            (Some("met"), true) => Rank::Met,
            (Some("undecided"), true) => Rank::Undecided,
            _ => Rank::NotMet,
        }
    }

    /// What a click on its row unfolds, one line each: its check settings, source and
    /// assumptions, the run that judged it and when, an interval against its tolerance band, where
    /// a limit was first broken, why it can't be met, and what to do. `stage` gives the settings
    /// its stage checks it with, and `checked_at` when that check ended.
    pub fn details(&self, stage: &CheckSettings, checked_at: Option<&str>) -> Vec<String> {
        let mut details = Vec::new();
        match &self.settings {
            Some(own) => details.push(format!("Its check runs over {}, its own settings", own.words())),
            None => details.push(format!("Its check runs over {}, as its stage's do", stage.words())),
        }
        if let Some(source) = &self.source {
            details.push(format!("Source: {source}"));
        }
        if let Some(assumptions) = &self.assumptions {
            details.push(format!("Assumes: {assumptions}"));
        }
        if let Some(run) = &self.run {
            let when = checked_at.map(|at| format!(", ended {}", when(at))).unwrap_or_default();
            details.push(format!("Judged by {run}{when}: {}", self.verdict_text()));
        }
        match (&self.ci95, &self.band) {
            (Some([low, high]), Some([from, to])) => details.push(format!("95% interval {low} to {high}, against the band {from} to {to}")),
            (Some([low, high]), None) => details.push(format!("95% interval {low} to {high}")),
            (None, Some([from, to])) => details.push(format!("Met between {from} and {to}")),
            (None, None) => {}
        }
        if let Some(violation) = &self.violation {
            details.push(capitalised(&violation.text()));
        }
        if let Some(why) = &self.cannot_be_met {
            details.push(format!("Can't be met: {}", why.strip_prefix("it can't be met: ").unwrap_or(why)));
        }
        if let Some(note) = &self.note {
            details.push(capitalised(note));
        }
        details
    }

    fn from_json(line: &Value) -> ExpectationLine {
        let pair = |value: &Value| match value.as_array().map(Vec::as_slice) {
            Some([low, high]) => Some([text(low), text(high)]),
            _ => None,
        };
        let violation = &line["violation"];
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
            assumptions: optional(&line["assumptions"]),
            settings: line.get("settings").filter(|settings| settings.is_object()).map(CheckSettings::from_json),
            run: optional(&line["run"]),
            ci95: pair(&line["ci95"]),
            band: pair(&line["band"]),
            violation: violation.is_object().then(|| Violation {
                observation: violation["observation"].as_u64().unwrap_or_default(),
                time: text(&violation["time"]),
                object: text(&violation["object"]),
                mu: violation["mu"].as_u64().unwrap_or_default(),
                value: optional(&violation["value"]),
                class: optional(&violation["class"]),
                step: optional(&violation["step"]),
            }),
            request: optional(&line["request"]),
            replaces: optional(&line["replaces"]),
        }
    }
}

/// When something happened, as `get_status` gives it, to the minute: "2026-12-01 13:11 UTC".
pub fn when(at: &str) -> String {
    let at = at.trim_end_matches('Z').replace('T', " ");
    let minute: String = at.chars().take(16).collect();
    format!("{minute} UTC")
}

pub(crate) fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + chars.as_str())
}

/// The next step as `get_status` gives it as data: its kind, whose move it is and what it is about.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NextStep {
    pub kind: String,
    /// user, agent, anyone, crabsim or nobody.
    pub whose: String,
    pub agent: Option<String>,
    pub requests: Vec<String>,
    pub lines: Vec<String>,
    pub stage: Option<String>,
}

/// The button the next step's box offers when the move is the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextButton {
    /// Scrolls to the request's card.
    Answer(String),
    Verify,
    Validate,
    /// Opens Validate's list of the model's problems.
    ShowProblems,
    /// Puts the cursor in the field for a line of the user's own.
    AddLine,
}

impl NextButton {
    pub fn label(&self) -> String {
        match self {
            NextButton::Answer(request) => format!("Answer {request}"),
            NextButton::Verify => "Verify".to_string(),
            NextButton::Validate => "Validate".to_string(),
            NextButton::ShowProblems => "Show problems".to_string(),
            NextButton::AddLine => "Add a line".to_string(),
        }
    }
}

/// Where the open model stands.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// draft, verified or validated.
    pub stage: String,
    /// How many problems the model has, which stop it running.
    pub problems: usize,
    pub verification: StageCheck,
    pub validation: StageCheck,
    pub requests: Vec<RequestLine>,
    /// The agreed expectations.
    pub expectations: Vec<ExpectationLine>,
    /// The next step in crabsim's sentence, which names operations.
    pub next: String,
    pub next_step: NextStep,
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

/// `ids` as the window writes them in a sentence, each as code: "`a`", "`a` and `b`", "`a`, `b` and `c`".
fn listed(ids: &[String]) -> String {
    let quoted: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A row of a stage's agreed lines.
#[derive(Debug, Clone, PartialEq)]
pub enum Row<'s> {
    Line(&'s ExpectationLine),
    /// More of a request's lines, all met, folded into one row.
    More { request: String, more: usize },
}

impl Status {
    /// From `get_status`'s output.
    pub fn from_json(status: &Value) -> Status {
        let check = |check: &Value| StageCheck {
            passed: check["passed"] == true,
            current: check["current"] == true,
            running: texts(&check["running"]),
            summary: text(&check["summary"]),
            runs: texts(&check["runs"]),
            checked_at: optional(&check["checked_at"]),
            settings: CheckSettings::from_json(&check["settings"]),
            findings: check["findings"]
                .as_array()
                .map(|findings| findings.iter().map(FindingLine::from_json).collect())
                .unwrap_or_default(),
        };
        let step = &status["next_step"];
        Status {
            stage: text(&status["stage"]),
            problems: status["problems"].as_u64().unwrap_or_default() as usize,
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
                    library: crabsim_chat::requests::library_words(request),
                    choices: None,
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
            next_step: NextStep {
                kind: text(&step["kind"]),
                whose: text(&step["whose"]),
                agent: optional(&step["agent"]),
                requests: texts(&step["requests"]),
                lines: texts(&step["lines"]),
                stage: optional(&step["stage"]),
            },
        }
    }

    /// A check is going, so the window reads the status again until it ends.
    pub fn checking(&self) -> bool {
        !self.verification.running.is_empty() || !self.validation.running.is_empty()
    }

    /// The requests waiting for the user's answer, by id.
    pub fn to_answer(&self) -> Vec<String> {
        self.requests.iter().filter(|request| request.awaits_user()).map(|request| request.id.clone()).collect()
    }

    pub fn request(&self, id: &str) -> Option<&RequestLine> {
        self.requests.iter().find(|request| request.id == id)
    }

    /// The agreed expectations that came from a request.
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

    /// The stage's latest check.
    pub fn check_of(&self, stage: &str) -> &StageCheck {
        if stage == "validation" { &self.validation } else { &self.verification }
    }

    /// What a check of `stage` judges: its agreed lines, and the drafts of waiting requests.
    fn judged_at(&self, stage: &str) -> Vec<&ExpectationLine> {
        let drafts = self.requests.iter().filter(|request| request.state == "waiting").flat_map(|request| &request.drafts);
        self.expectations.iter().chain(drafts).filter(|line| line.stage == stage).collect()
    }

    /// What the checks of `stage` run over, in words: its settings, unless its lines have their
    /// own, such as "20 days, 20 observations, set by its lines" (issue 384).
    pub fn checks_over(&self, stage: &str) -> String {
        let default = &self.check_of(stage).settings;
        let lines = self.judged_at(stage);
        let own: Vec<&CheckSettings> = lines.iter().filter_map(|line| line.settings.as_ref()).filter(|own| *own != default).collect();
        match own.as_slice() {
            [] => default.words(),
            [first, rest @ ..] if own.len() == lines.len() => {
                if rest.iter().all(|other| other == first) {
                    format!("{}, set by its line{}", first.words(), if rest.is_empty() { "" } else { "s" })
                } else {
                    "each line by settings of its own".to_string()
                }
            }
            [_] => format!("{}, and 1 line by settings of its own", default.words()),
            more => format!("{}, and {} lines by settings of their own", default.words(), more.len()),
        }
    }

    /// Whether every line a check of `stage` judges has settings of its own, which come before the
    /// stage's.
    pub fn all_have_settings(&self, stage: &str) -> bool {
        let lines = self.judged_at(stage);
        !lines.is_empty() && lines.iter().all(|line| line.settings.is_some())
    }

    /// The waiting requests, shown as cards: those waiting for the user's answer first.
    pub fn cards(&self) -> Vec<&RequestLine> {
        let waiting = self.requests.iter().filter(|request| request.state == "waiting");
        waiting.clone().filter(|request| request.awaits_user()).chain(waiting.filter(|request| !request.awaits_user())).collect()
    }

    /// The requests that stand: accepted, and not superseded.
    pub fn standing(&self) -> Vec<&RequestLine> {
        self.requests.iter().filter(|request| request.stands()).collect()
    }

    /// The requests declined or superseded.
    pub fn set_aside(&self) -> Vec<&RequestLine> {
        self.requests.iter().filter(|request| request.folded()).collect()
    }

    /// The agreed lines of `stage` as rows: not met first, then undecided, not checked as the model
    /// is now, met, each in the model's order. A request's met lines, all of its lines at the stage
    /// being met, show its first line and fold the rest into one row, unless `unfolded` holds the
    /// request's id.
    pub fn stage_rows(&self, stage: &str, unfolded: &HashSet<String>) -> Vec<Row<'_>> {
        let lines: Vec<&ExpectationLine> = self.expectations.iter().filter(|line| line.stage == stage).collect();
        let mut rows = Vec::new();
        for rank in [Rank::NotMet, Rank::Undecided, Rank::NotChecked] {
            rows.extend(lines.iter().filter(|line| line.rank() == rank).map(|line| Row::Line(line)));
        }
        let met: Vec<&ExpectationLine> = lines.iter().copied().filter(|line| line.rank() == Rank::Met).collect();
        // Each request's met lines together, in the order its first comes, the user's own last.
        let mut order: Vec<Option<&str>> = Vec::new();
        for line in &met {
            if !order.contains(&line.request.as_deref()) {
                order.push(line.request.as_deref());
            }
        }
        order.sort_by_key(|request| request.is_none());
        for request in order {
            let of: Vec<&ExpectationLine> = met.iter().copied().filter(|line| line.request.as_deref() == request).collect();
            let all_met = request.is_some_and(|request| lines.iter().filter(|line| line.request.as_deref() == Some(request)).all(|line| line.rank() == Rank::Met));
            match request {
                Some(request) if all_met && of.len() > 1 && !unfolded.contains(request) => {
                    rows.push(Row::Line(of[0]));
                    rows.push(Row::More { request: request.to_string(), more: of.len() - 1 });
                }
                _ => rows.extend(of.into_iter().map(Row::Line)),
            }
        }
        rows
    }

    /// The next step worded for the user, backticks marking what is drawn as code.
    pub fn next_words(&self) -> String {
        let step = &self.next_step;
        let requests = step.requests.join(" and ");
        let agent = step.agent.as_deref().unwrap_or("its agent");
        let stage = step.stage.as_deref().unwrap_or("verification");
        let (is, it) = if step.lines.len() == 1 { ("is", "it") } else { ("are", "them") };
        match step.kind.as_str() {
            "fix_problems" if self.problems == 1 => "Fix the model's problem: it stops the model running.".to_string(),
            "fix_problems" => format!("Fix the model's {} problems: they stop it running.", self.problems),
            "agree" => "Agree what the model must do: add a line of your own, or tell an agent what you want and answer the request it proposes.".to_string(),
            "drafts_cannot_be_met" if step.whose == "user" => {
                format!("crabsim works out that {} in {requests} can't be met as the model is: ask for changes, decline it, or change the model.", listed(&step.lines))
            }
            "drafts_cannot_be_met" => format!("Waiting for {agent} to revise {requests}: crabsim works out that {} can't be met as the model is.", listed(&step.lines)),
            "cannot_be_met" => format!("crabsim works out that {} can't be met as the model is: change the model, or change {it}.", listed(&step.lines)),
            "revise" => format!("Waiting for {agent} to revise {requests}."),
            "answer" => format!("Answer {requests}: accept if it says what you want, ask for changes, or decline it, saying why."),
            "wait_for_check" => format!("crabsim is checking the {stage} stage."),
            "check" if stage == "validation" => "Validate the model: it changed since its last validation, or its lines did.".to_string(),
            "check" => "Verify the model: it changed since its last verification, or its lines did.".to_string(),
            "observe_more" => format!("{} {is} undecided: give the {stage} stage more observations with its pencil.", listed(&step.lines)),
            "change_model" => format!("Change the model until {} {is} met, or change {it} if {} can't be.", listed(&step.lines), if step.lines.len() == 1 { "it" } else { "they" }),
            "add_validation" => {
                "Verified. To validate it, add randomness, such as failures, and reference figures from the real line: lines at the validation stage with a tolerance and their source, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`.".to_string()
            }
            "gridlock" => {
                let cycle = self.check_of(stage).findings.iter().find(|finding| finding.is_gridlock()).map(|finding| finding.objects.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                format!("Every {stage} line is met, but its check found {cycle} stuck for good, each waiting for the next. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to.")
            }
            "done" => "Nothing: every agreed line is met, and the model is validated.".to_string(),
            // A kind this window doesn't know yet: crabsim's own sentence.
            _ => capitalised(&self.next),
        }
    }

    /// The button the next step's box offers, when the move is the user's.
    pub fn next_button(&self) -> Option<NextButton> {
        let step = &self.next_step;
        match step.kind.as_str() {
            "fix_problems" => Some(NextButton::ShowProblems),
            "agree" => Some(NextButton::AddLine),
            "answer" | "drafts_cannot_be_met" if step.whose == "user" => step.requests.first().cloned().map(NextButton::Answer),
            "check" if step.stage.as_deref() == Some("validation") => Some(NextButton::Validate),
            "check" => Some(NextButton::Verify),
            _ => None,
        }
    }
}

/// The pieces of a line's text, each with the object it names if it is one, so a name is a link
/// that selects it on the canvas. Names match whole, at word boundaries, the longest first.
pub fn line_parts(text: &str, names: &[String]) -> Vec<(String, Option<String>)> {
    let mut sorted: Vec<&String> = names.iter().filter(|name| !name.is_empty()).collect();
    sorted.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    let mut parts: Vec<(String, Option<String>)> = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let found = boundary(before).then(|| sorted.iter().find(|name| rest.starts_with(name.as_str()) && boundary(rest[name.len()..].chars().next()))).flatten();
        match found {
            Some(name) => {
                if !plain.is_empty() {
                    parts.push((std::mem::take(&mut plain), None));
                }
                parts.push((name.to_string(), Some(name.to_string())));
                at += name.len();
            }
            None => {
                let c = rest.chars().next().expect("not at the end");
                plain.push(c);
                at += c.len_utf8();
            }
        }
    }
    if !plain.is_empty() {
        parts.push((plain, None));
    }
    parts
}

/// Whether `text` is a line crabsim can judge in `model`, checked as it is typed by crabsim's own
/// reader: why not, saying at which character it fails, or what in the model it doesn't fit.
pub fn check_line(text: &str, model: &crabsim_model::Model) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Type a line, such as `Press.working_share since start >= 60%`".to_string());
    }
    crabsim_model::expect::Check::parse(text).map_err(|error| format!("At character {}: {}", error.at, error.message))?;
    // Against the model: its names, figures and states, as a line of it.
    let mut trial = model.clone();
    let id = "line-being-typed";
    trial.expectations.push(crabsim_model::Expectation::new(id, text));
    let pointer = format!("/expectations/{}", trial.expectations.len() - 1);
    // Checked as it is held, its libraries' classes linked, which its saved text wouldn't have.
    match trial.check().iter().find(|problem| problem.pointer.starts_with(&pointer)) {
        Some(problem) => Err(capitalised(&problem.message)),
        None => Ok(()),
    }
}

/// The lines checked as they were typed, by their text, for the model whose hash they were checked
/// against: checking one against the model reads a copy of it, too slow to do on every frame of a
/// large model.
#[derive(Debug, Clone, Default)]
pub struct LineChecks {
    of: Option<String>,
    known: HashMap<String, Result<(), String>>,
}

/// The most lines `LineChecks` keeps before it starts afresh.
const CHECKS_KEPT: usize = 64;

impl LineChecks {
    /// `check_line` of `text` in `model`, whose file's hash is `of`, worked out once for each.
    pub fn check(&mut self, text: &str, model: &crabsim_model::Model, of: Option<&str>) -> Result<(), String> {
        if self.of.as_deref() != of || self.known.len() >= CHECKS_KEPT {
            self.of = of.map(str::to_string);
            self.known.clear();
        }
        self.known.entry(text.to_string()).or_insert_with(|| check_line(text, model)).clone()
    }
}

/// A line being written or changed in the window: the user's own, new or agreed, or a draft.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LineEdit {
    pub text: String,
    /// verification or validation.
    pub stage: String,
    pub source: String,
    pub assumptions: String,
    /// Its own check settings, empty for its stage's.
    pub length: String,
    pub warm_up: String,
    pub observations: String,
}

impl LineEdit {
    /// A new line, at verification.
    pub fn new() -> LineEdit {
        LineEdit { stage: "verification".to_string(), ..LineEdit::default() }
    }

    /// An agreed line as it is, to change: its own check settings only where they differ from
    /// `stage`'s, the settings its stage checks it with.
    pub fn of(line: &ExpectationLine, stage: &CheckSettings) -> LineEdit {
        let own = line.settings.clone().unwrap_or_else(|| stage.clone());
        let differing = |own: &str, stage: &str| if own == stage { String::new() } else { own.to_string() };
        LineEdit {
            text: line.text.clone(),
            stage: line.stage.clone(),
            source: line.source.clone().unwrap_or_default(),
            assumptions: line.assumptions.clone().unwrap_or_default(),
            length: differing(&own.length, &stage.length),
            warm_up: differing(&own.warm_up, &stage.warm_up),
            observations: differing(&own.observations.to_string(), &stage.observations.to_string()),
        }
    }

    /// Its observations as a number: none when empty, an error when not a whole number from 1.
    pub fn observations(&self) -> Result<Option<u32>, String> {
        let typed = self.observations.trim();
        if typed.is_empty() {
            return Ok(None);
        }
        typed.parse::<u32>().ok().filter(|count| *count >= 1).map(Some).ok_or_else(|| format!("Observations are a whole number from 1, not `{typed}`"))
    }
}

/// A stage's check settings being changed with its pencil.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SettingsEdit {
    pub length: String,
    pub warm_up: String,
    pub observations: String,
}

impl SettingsEdit {
    pub fn of(settings: &CheckSettings) -> SettingsEdit {
        SettingsEdit { length: settings.length.clone(), warm_up: settings.warm_up.clone(), observations: settings.observations.to_string() }
    }

    /// What is typed, checked: a length and a warm-up crabsim reads as times, and observations
    /// from 1 to 10,000.
    pub fn checked(&self) -> Result<(String, String, u32), String> {
        let time = |what: &str, typed: &str| crabsim::time::parse_time(typed).map(|_| typed.trim().to_string()).ok_or_else(|| format!("The {what} is a time, such as `8h` or `1d`, not `{typed}`"));
        let length = time("length", &self.length)?;
        let warm_up = if self.warm_up.trim().is_empty() { "0s".to_string() } else { time("warm-up", &self.warm_up)? };
        let observations = self.observations.trim().parse::<u32>().ok().filter(|count| (1..=10_000).contains(count)).ok_or_else(|| format!("Observations are from 1 to 10,000, not `{}`", self.observations.trim()))?;
        Ok((length, warm_up, observations))
    }
}

/// The form of a kind of line, with examples, as the `syntax` operation gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Syntax {
    /// What it is.
    pub what: String,
    /// Its form, `<…>` for what is filled in and `[…]` for what may be left out.
    pub form: String,
    /// Each example's text and what it means.
    pub examples: Vec<(String, String)>,
}

impl Syntax {
    /// From the `syntax` operation's output.
    pub fn from_json(syntax: &Value) -> Syntax {
        Syntax {
            what: text(&syntax["what"]),
            form: text(&syntax["form"]),
            examples: syntax["examples"].as_array().into_iter().flatten().map(|example| (text(&example["text"]), text(&example["means"]))).collect(),
        }
    }
}

/// A draft being changed in place on its card.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DraftEdit {
    /// Its text as the window read it when the pencil was pressed.
    pub was: String,
    pub text: String,
    /// The agent's text, once Save found the agent had revised it since.
    pub revised: Option<String>,
}

/// Whether a line is a "needed" line, which the mix check is offered for.
pub fn is_needed_line(text: &str) -> bool {
    crabsim_model::expect::Check::parse(text).is_ok_and(|check| check.is_needed())
}

/// What `query_model`'s `mix` found for the needed line `id`, in words for the Status window.
pub fn mix_words(answer: &Value, id: &str) -> Vec<String> {
    let mut words = Vec::new();
    let to = answer["to"].as_str().unwrap_or_default();
    let line = answer["lines"].as_array().into_iter().flatten().find(|line| line["id"] == id);
    if let Some(line) = line {
        words.push(format!("The line's mix: {}", text(&line["line_mix"])));
        match line["model_mix"].as_str() {
            Some(model) if line["drifts"] == true => words.push(format!("The model sends {model}: further from the line's than its tolerance, so a run won't meet it")),
            Some(model) => words.push(format!("The model sends {model}: within the line's tolerance")),
            None => {}
        }
        match (line["count"].as_u64(), line["needed"].as_u64()) {
            (Some(count), Some(needed)) => words.push(format!("{to} has {count}, {needed} needed: {}", text(&line["working"]))),
            _ => words.push(capitalised(&text(&line["working"]))),
        }
    }
    if answer["settled"] != true {
        let partly: Vec<String> = answer["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|source| source["reach"] == "sometimes" || (source["reach"] == "always" && source["per_hour"].is_null()))
            .map(|source| text(&source["source"]))
            .collect();
        words.push(format!("Only a run tells the whole mix: {} send{} MUs elsewhere too, or as fast as they leave", partly.join(", "), if partly.len() == 1 { "s" } else { "" }));
    }
    words
}

/// What the user does in the Status window.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusAction {
    /// Answers a waiting request: `accept`, `ask_for_changes` or `decline`, with the comment typed
    /// on its card.
    Answer { request: String, answer: &'static str, comment: Option<String>, with: AcceptedWith },
    /// Checks a stage: verification or validation.
    Check(&'static str),
    ChangeDraft { request: String, id: String, was: String, text: String },
    RemoveDraft { request: String, id: String, was: String },
    AddLine(LineEdit),
    ChangeLine { id: String, edit: LineEdit },
    RemoveLine(String),
    StageSettings { stage: String, edit: SettingsEdit },
    RemoveRequests(Vec<String>),
    /// Opens Validate's list of the model's problems, in the main window.
    ShowProblems,
    /// Selects the object on the canvas.
    Select(String),
    /// Shows a run in the Runs tab, such as the one that judged a line.
    OpenRun(String),
    /// Shows the examples of lines `syntax` gives.
    Syntax,
    /// Works out, without a run, the mix the model sends to a needed line's Stations, by the
    /// line's id and text (spec issue 255).
    CheckMix { id: String, text: String },
}

impl StatusAction {
    /// Whether the user is asked first, whoever holds the model: removing requests.
    pub fn asks_first(&self) -> bool {
        matches!(self, StatusAction::RemoveRequests(_) | StatusAction::RemoveLine(_))
    }

    /// Whether it changes the model file as an ordinary change of the user's, which asks "Change
    /// anyway" while an agent holds the model. An answer and a change to a draft pass the agent's
    /// claim, being part of answering.
    pub fn takes_over(&self) -> bool {
        matches!(self, StatusAction::AddLine(_) | StatusAction::ChangeLine { .. } | StatusAction::RemoveLine(_) | StatusAction::StageSettings { .. } | StatusAction::RemoveRequests(_))
    }
}

/// A question the Status window asks before it acts.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub text: String,
    /// The button's label, such as "Remove" or "Change anyway".
    pub yes: String,
    pub action: StatusAction,
    pub take_over: bool,
}

/// What `check_stage` gave for a press on Verify or Validate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckGiven {
    pub runs: Vec<String>,
    /// The check was started by the press, rather than one already done or going.
    pub started: bool,
}

/// The bottom dock's What the model must do tab (spec issue 172, PR 4, moved into the dock by spec
/// issue 297, PR 4): what is typed and unfolded in it, and what takes the keyboard. No egui or
/// Bevy types.
#[derive(Debug, Clone, Default)]
pub struct StatusTab {
    /// Its first control is to take the keyboard, once.
    keyboard_wanted: bool,
    /// The request whose card, or the line whose row (`line <id>`), to scroll to, once.
    scroll_to: Option<String>,
    /// The field for a line of the user's own is to take the keyboard, once.
    line_wanted: bool,
    /// The field a pencil opened is to take the keyboard, once: a draft's by its request and id, a
    /// line's by its id, a stage's settings by the stage.
    field_wanted: Option<String>,
    /// How many problems the model has: with any, nothing can be checked until they are fixed.
    pub problems: usize,
    /// One of its controls had the keyboard on the last frame.
    pub had_keyboard: bool,
    /// What is typed on each waiting request's card, by its id.
    pub comments: HashMap<String, String>,
    /// What the user chose on a waiting request's card in place of what its agent proposed, by its
    /// id: read by `choices_of`, which passes over one for a question no longer asked.
    pub choices: HashMap<String, RequestChoices>,
    /// The drafts being changed, by request and draft id.
    pub drafts: HashMap<(String, String), DraftEdit>,
    /// The user's own lines being changed, by id.
    pub lines: HashMap<String, LineEdit>,
    /// The line of the user's own being written at the foot of the list.
    pub new_line: LineEdit,
    /// A stage's settings being changed: the stage and what is typed.
    pub settings: Option<(String, SettingsEdit)>,
    /// Rows, groups and requests unfolded, by key.
    pub unfolded: HashSet<String>,
    /// What the last action did, or why it was refused: `say` sets it.
    note: Option<String>,
    /// The stage of the check the note is about and what the press on it gave, if it is about one.
    checked: Option<(String, CheckGiven)>,
    /// A question waiting for the user's answer.
    pub asking: Option<Question>,
    /// The forms of lines and their examples, once `?` asked for them.
    pub syntax: Option<Result<Vec<Syntax>, String>>,
    /// The lines typed, as checked against the model.
    pub checks: LineChecks,
    /// For each needed line checked, by its id, what the mix check found, in words.
    pub mixes: HashMap<String, Result<Vec<String>, String>>,
}

impl StatusTab {
    pub fn new() -> StatusTab {
        StatusTab { new_line: LineEdit::new(), ..StatusTab::default() }
    }

    /// What the last action did, or why it was refused, shown until the next one.
    pub fn say(&mut self, note: String) {
        self.note = Some(note);
        self.checked = None;
    }

    /// What the last action did, or why it was refused.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Verify or Validate was pressed: says which runs check `stage`, until `follow_check` sees
    /// that they ended.
    pub fn check_given(&mut self, stage: &str, given: CheckGiven) {
        self.note = Some(format!("Checking {stage} with {}", given.runs.join(", ")));
        self.checked = Some((stage.to_string(), given));
    }

    /// Takes the status as read, and the note about a check with it once that check has ended,
    /// its verdicts showing how (issue 381). A press on a stage already checked as the model is
    /// says so instead, until the model changes.
    pub fn follow_check(&mut self, status: &Status) {
        let Some((stage, given)) = self.checked.as_mut() else { return };
        let check = status.check_of(stage);
        if given.runs.iter().any(|run| check.running.contains(run)) {
            // One that was going already ends as one the press started does.
            given.started = true;
        } else if !given.started && check.current {
            self.note = Some(format!("{} was checked by {} already, and nothing has changed since", capitalised(stage), given.runs.join(", ")));
        } else {
            self.note = None;
            self.checked = None;
        }
    }

    /// The choices on `request`'s card: the user's while the request still asks the same, else
    /// what its agent proposed. None for a request that carries none.
    pub fn choices_of(&self, request: &RequestLine) -> Option<RequestChoices> {
        let proposed = request.choices.as_ref()?;
        Some(self.choices.get(&request.id).filter(|chosen| chosen.asks_as(proposed)).unwrap_or(proposed).clone())
    }

    /// `t5` or a link to it: the keyboard goes to its first control.
    pub fn open(&mut self) {
        self.keyboard_wanted = true;
    }

    /// Opens it at a request's card: the next step's Answer, or the chat card's Open in Status.
    pub fn open_at(&mut self, request: &str) {
        self.open();
        self.keyboard_wanted = false;
        self.scroll_to = Some(request.to_string());
    }

    /// Opens it at an agreed line, unfolded: a verdict badge's click on the canvas.
    pub fn open_at_line(&mut self, id: &str) {
        let key = format!("line {id}");
        self.open();
        self.keyboard_wanted = false;
        self.unfolded.insert(key.clone());
        self.scroll_to = Some(key);
    }

    /// Puts the cursor in the field for a line of the user's own: the next step's Add a line.
    pub fn want_line(&mut self) {
        self.line_wanted = true;
    }

    /// Whether its first control is to take the keyboard, once.
    pub fn take_keyboard_wish(&mut self) -> bool {
        std::mem::take(&mut self.keyboard_wanted)
    }

    /// The request whose card, or the line whose row (`line <id>`), to scroll to, once.
    pub fn take_scroll(&mut self) -> Option<String> {
        self.scroll_to.take()
    }

    /// Whether the field for a line of the user's own is to take the keyboard, once.
    pub fn take_line_wish(&mut self) -> bool {
        std::mem::take(&mut self.line_wanted)
    }

    /// Whether the field opened for `key` is to take the keyboard, once.
    pub fn take_field_wish(&mut self, key: &str) -> bool {
        if self.field_wanted.as_deref() == Some(key) {
            self.field_wanted = None;
            return true;
        }
        false
    }

    /// Flips whether a row, group or request is unfolded.
    pub fn toggle(&mut self, key: &str) {
        if !self.unfolded.remove(key) {
            self.unfolded.insert(key.to_string());
        }
    }

    pub fn is_unfolded(&self, key: &str) -> bool {
        self.unfolded.contains(key)
    }

    /// The pencil on a draft: a field with its text.
    pub fn edit_draft(&mut self, request: &str, draft: &ExpectationLine) {
        self.drafts.insert((request.to_string(), draft.id.clone()), DraftEdit { was: draft.text.clone(), text: draft.text.clone(), revised: None });
        self.field_wanted = Some(format!("draft {request} {}", draft.id));
    }

    /// The pencil on a line of the user's own: its fields, `stage` being the settings its stage
    /// checks it with.
    pub fn edit_line(&mut self, line: &ExpectationLine, stage: &CheckSettings) {
        self.lines.insert(line.id.clone(), LineEdit::of(line, stage));
        self.field_wanted = Some(format!("change {}", line.id));
    }

    /// The pencil on a stage's settings.
    pub fn edit_settings(&mut self, stage: &str, settings: &CheckSettings) {
        self.settings = Some((stage.to_string(), SettingsEdit::of(settings)));
        self.field_wanted = Some(format!("stage {stage}"));
    }

    /// What is left of the window's fields once an action went through: a change saved, the field
    /// it came from closes.
    pub fn done(&mut self, action: &StatusAction) {
        match action {
            StatusAction::Answer { request, .. } => {
                self.comments.remove(request);
                self.choices.remove(request);
            }
            StatusAction::ChangeDraft { request, id, .. } | StatusAction::RemoveDraft { request, id, .. } => {
                self.drafts.remove(&(request.clone(), id.clone()));
            }
            StatusAction::AddLine(_) => {
                let stage = std::mem::take(&mut self.new_line.stage);
                self.new_line = LineEdit { stage, ..LineEdit::default() };
            }
            StatusAction::ChangeLine { id, .. } => {
                self.lines.remove(id);
            }
            StatusAction::StageSettings { .. } => self.settings = None,
            _ => {}
        }
    }

    /// Another model opened: what was typed and unfolded for the last one goes.
    pub fn another_model(&mut self) {
        *self = StatusTab::new();
    }

    /// Save on a draft refused, its agent having revised it since: the agent's new text shows above
    /// the field, which keeps what the user typed, now from the new text.
    pub fn revised(&mut self, request: &str, id: &str, now: String) {
        if let Some(edit) = self.drafts.get_mut(&(request.to_string(), id.to_string())) {
            edit.was = now.clone();
            edit.revised = Some(now);
        }
    }
}
