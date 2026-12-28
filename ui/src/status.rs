//! Where the open model stands, as the What the model must do tab shows it (ADR 0030, ADR 0043):
//! how many of its scenarios are met, a block for each with its verdict, conditions and the
//! expectations that count in it, the next step worded for the user, the requests waiting for the
//! user as cards, and the requests that stand or were set aside, read with `get_status`. The user
//! answers a waiting request here, changes or removes its drafts, adds, changes and removes
//! scenarios, their changed values and lines of their own, runs scenarios and removes requests.
//! Plain Rust with no egui types, so it is tested without a window.

use crate::expecting::Fields;
use crate::layout_rules::{RuleEdit, RuleFields, Rules};
use crate::scenarios::{Facts, RowEdit, ScenarioEdit};
use crate::shared_libraries::{AcceptedWith, RequestChoices};
use crabsim_model::ChangedValue;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// How a scenario runs: its length after the warm-up, the warm-up and how many runs, as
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

    /// In words, such as "1 day after 4 h warm-up, 1 run" or "20 days, average of 20 runs".
    pub fn words(&self) -> String {
        let runs = if self.observations == 1 { "1 run".to_string() } else { format!("average of {} runs", self.observations) };
        let warm_up = crabsim::time::parse_time(&self.warm_up).filter(|warm_up| warm_up.as_millis() > 0);
        match warm_up {
            Some(warm_up) => format!("{} after {} warm-up, {runs}", length_words(&self.length), duration_words(warm_up.as_millis())),
            None => format!("{}, {runs}", length_words(&self.length)),
        }
    }

    /// Its runs and how long each is, such as "average of 20 runs of 20 days" or "1 run of 1 day".
    pub fn runs_words(&self) -> String {
        let runs = if self.observations == 1 { "1 run".to_string() } else { format!("average of {} runs", self.observations) };
        format!("{runs} of {}", length_words(&self.length))
    }
}

/// A length of time as `CheckSettings::words` says it, such as "1 day" or "8 h".
fn length_words(length: &str) -> String {
    crabsim::time::parse_time(length).map_or_else(|| length.to_string(), |length| duration_words(length.as_millis()))
}

/// `millis` in words: whole days as "1 day" or "7 days", then hours, minutes and seconds with
/// their units, such as "1 day 2 h" or "90 s".
pub(crate) fn duration_words(millis: u64) -> String {
    const DAY: u64 = 86_400_000;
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

/// How strongly the window colours a word about a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Met,
    Bad,
    /// Something to do or to wait for: undecided, not run yet, running.
    Note,
    Quiet,
}

/// A scenario as its block shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScenarioBlock {
    pub name: String,
    /// The worst of its agreed expectations' verdicts in its latest check: met, not_met,
    /// undecided or error.
    pub verdict: Option<String>,
    /// The check was of the scenario as it is now.
    pub current: bool,
    /// The run of its latest finished check.
    pub run: Option<String>,
    /// Runs of a check still going.
    pub running: Vec<String>,
    /// Such as "met by run-4, not checked since change 12".
    pub summary: String,
    /// When its latest check ended, UTC.
    pub checked_at: Option<String>,
    /// How it runs, none while its changed values are wrong.
    pub settings: Option<CheckSettings>,
    pub runs_by_itself: bool,
    /// About how many runs in all would decide what is undecided in it.
    pub observations_needed: Option<u32>,
    /// What is wrong with its changed values, so that it can't run.
    pub problems: Vec<String>,
    /// Its latest check used a library draft, on which nothing counts as met.
    pub on_library_draft: bool,
    /// crabsim's own notes on the latest check, never verdicts: gridlocks (spec issue 253).
    pub findings: Vec<FindingLine>,
    /// An agreed expectation counts in it.
    pub judges: bool,
}

/// What to do about a scenario whose verdict is undecided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToDecide {
    /// About this many runs in all would decide it.
    Runs(u32),
    /// Its figure lies too close to its limit for as many runs as a scenario can have.
    TooClose,
    /// It holds in some runs and not in others, which more runs don't change.
    Varies,
}

impl ScenarioBlock {
    fn from_json(scenario: &Value) -> ScenarioBlock {
        ScenarioBlock {
            name: text(&scenario["name"]),
            verdict: optional(&scenario["verdict"]),
            current: scenario["current"] == true,
            run: optional(&scenario["run"]),
            running: texts(&scenario["running"]),
            summary: text(&scenario["summary"]),
            checked_at: optional(&scenario["checked_at"]),
            settings: scenario.get("settings").filter(|settings| settings.is_object()).map(CheckSettings::from_json),
            runs_by_itself: scenario["runs_by_itself"] == true,
            observations_needed: scenario["observations_needed"].as_u64().map(|count| count.min(u64::from(u32::MAX)) as u32),
            problems: problem_messages(&scenario["problems"]),
            on_library_draft: scenario["on_library_draft"] == true,
            findings: scenario["findings"].as_array().into_iter().flatten().map(FindingLine::from_json).collect(),
            judges: false,
        }
    }

    /// Its verdict as its header words it.
    pub fn verdict_text(&self) -> (String, Tone) {
        let say = |text: &str, tone| (text.to_string(), tone);
        if !self.problems.is_empty() {
            return say("can't run", Tone::Bad);
        }
        if !self.running.is_empty() {
            return say("running", Tone::Note);
        }
        match (self.verdict.as_deref(), self.current) {
            (None, _) if !self.judges => say("no expectations yet", Tone::Quiet),
            (None, _) if self.run.is_none() => say("not run yet", Tone::Note),
            (None, _) => say("not run since a change", Tone::Note),
            (Some(verdict), false) => (format!("{} before a change", verdict_words(verdict)), Tone::Quiet),
            (Some("met"), true) if self.on_library_draft => say("met on a library draft", Tone::Note),
            (Some(verdict), true) => (verdict_words(verdict), verdict_tone(verdict)),
        }
    }

    /// What its faint second line says, if there is anything to: that its latest check is older
    /// than the scenario is now.
    pub fn since(&self) -> Option<String> {
        (self.problems.is_empty() && self.running.is_empty() && self.run.is_some() && !self.current).then(|| format!("{}. Run it to judge it as it is now", capitalised(&self.summary)))
    }

    /// What Open results says when hovered.
    pub fn results_hover(&self) -> String {
        let run = self.run.as_deref().unwrap_or_default();
        let ended = self.checked_at.as_deref().map(|at| format!(", which ended {}", when(at))).unwrap_or_default();
        let older = if self.current { "" } else { ". The model or the scenario changed since" };
        format!("Shows the figures and verdicts of {run}{ended}{older}")
    }

    /// Whether it is undecided as it is now, and what would decide it.
    pub fn to_decide(&self) -> Option<ToDecide> {
        let undecided = self.current && self.verdict.as_deref() == Some("undecided") && self.running.is_empty() && self.problems.is_empty();
        undecided.then_some(match self.observations_needed {
            Some(runs) if runs <= crabsim_model::agree::MAX_OBSERVATIONS => ToDecide::Runs(runs),
            Some(_) => ToDecide::TooClose,
            None => ToDecide::Varies,
        })
    }

    pub fn is_met(&self) -> bool {
        self.verdict.as_deref() == Some("met") && !self.on_library_draft
    }
}

/// A verdict of `get_status` in words.
fn verdict_words(verdict: &str) -> String {
    verdict.replace('_', " ")
}

fn verdict_tone(verdict: &str) -> Tone {
    match verdict {
        "met" => Tone::Met,
        "undecided" => Tone::Note,
        _ => Tone::Bad,
    }
}

/// The messages of a list of problems as operations give them.
fn problem_messages(problems: &Value) -> Vec<String> {
    problems.as_array().into_iter().flatten().map(|problem| capitalised(&text(&problem["message"]))).collect()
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
    /// The scenarios it proposes, new or in the place of the model's.
    pub scenarios: Vec<ProposedScenario>,
    /// The model's scenarios it removes, by name.
    pub removes_scenarios: Vec<String>,
    /// What is wrong with its scenarios, or keeps it from being accepted.
    pub problems: Vec<String>,
    /// Once accepted, the agreed lines that came from it.
    pub lines: Vec<String>,
    pub superseded_by: Vec<String>,
    pub thread: Vec<SaidLine>,
}

/// A scenario a request proposes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProposedScenario {
    pub name: String,
    /// The scenario whose place it takes once accepted.
    pub replaces: Option<String>,
    /// How it runs, such as "20 days after 1 day warm-up, average of 20 runs".
    pub conditions: String,
    /// Each changed value in words.
    pub changes: Vec<String>,
}

impl ProposedScenario {
    fn from_json(proposal: &Value) -> ProposedScenario {
        let scenario = &proposal["scenario"];
        let settings = CheckSettings {
            length: scenario["length"].as_str().unwrap_or("1d").to_string(),
            warm_up: text(&scenario["warm_up"]),
            observations: scenario["observations"].as_u64().unwrap_or_default() as u32,
        };
        let mut conditions = match settings.observations {
            0 => CheckSettings { observations: 1, ..settings }.words().replace("1 run", "10 runs, or 1 where nothing is random"),
            _ => settings.words(),
        };
        match scenario["runs_by_itself"].as_bool() {
            Some(true) => conditions += ", running by itself",
            Some(false) => conditions += ", not running by itself",
            None => {}
        }
        ProposedScenario {
            name: text(&scenario["name"]),
            replaces: optional(&proposal["replaces"]),
            conditions,
            changes: scenario["changes"].as_array().into_iter().flatten().map(crate::scenarios::row_words).collect(),
        }
    }

    /// Such as "New scenario "A bad month"" or "Changes the scenario "A bad month"".
    pub fn title(&self) -> String {
        match &self.replaces {
            None => format!("New scenario \"{}\"", self.name),
            Some(out) if *out == self.name => format!("Changes the scenario \"{out}\""),
            Some(out) => format!("Replaces the scenario \"{out}\" with \"{}\"", self.name),
        }
    }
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

    /// What it gave: its agreed lines once accepted, else its drafts, by id, its scenarios, and what
    /// it removes.
    pub fn gave(&self) -> String {
        let mut gave: Vec<String> = if self.stands() { self.lines.clone() } else { self.drafts.iter().map(|draft| draft.id.clone()).collect() };
        gave.extend(self.removes.iter().map(|out| format!("removes {out}")));
        gave.extend(self.scenarios.iter().map(|scenario| format!("the scenario \"{}\"", scenario.name)));
        gave.extend(self.removes_scenarios.iter().map(|out| format!("removes the scenario \"{out}\"")));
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

/// A line in one of the scenarios it counts in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InScenario {
    pub scenario: String,
    /// met, not_met, undecided or error, from the scenario's latest check.
    pub verdict: Option<String>,
    /// The verdict is of the scenario as it is now.
    pub current: bool,
    pub found: Option<String>,
    pub note: Option<String>,
    /// Why crabsim works out without a run that it can't be met there, or contradicts another.
    pub cannot_be_met: Option<String>,
    /// The run that judged it.
    pub run: Option<String>,
    pub ci95: Option<[String; 2]>,
    pub violation: Option<Violation>,
    /// Its own request proposes this scenario, which runs once that is accepted.
    pub proposed: bool,
}

/// An agreed expectation or a draft line, as the window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExpectationLine {
    pub id: String,
    pub text: String,
    /// The scenarios it counts in, with its verdict in each.
    pub scenarios: Vec<InScenario>,
    pub band: Option<[String; 2]>,
    /// Where it comes from; for a reference figure, where it was measured.
    pub source: Option<String>,
    pub assumptions: Option<String>,
    /// An agreed line's request, none for the user's own.
    pub request: Option<String>,
    /// A draft's agreed line it replaces.
    pub replaces: Option<String>,
}

/// Where a line stands among its scenario's, the order the window lists them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    NotMet,
    Undecided,
    NotChecked,
    Met,
}

impl InScenario {
    /// Its verdict as the window words it.
    pub fn verdict_text(&self) -> (String, Tone) {
        match (&self.verdict, self.current) {
            (None, _) => ("unchecked".to_string(), Tone::Quiet),
            (Some(verdict), true) => (verdict_words(verdict), verdict_tone(verdict)),
            (Some(verdict), false) => (format!("{} before a change", verdict_words(verdict)), Tone::Quiet),
        }
    }

    /// Not met first, then undecided, not checked as the scenario is now, met.
    pub fn rank(&self) -> Rank {
        match (self.verdict.as_deref(), self.current) {
            (_, false) | (None, _) => Rank::NotChecked,
            (Some("met"), true) => Rank::Met,
            (Some("undecided"), true) => Rank::Undecided,
            _ => Rank::NotMet,
        }
    }

    fn from_json(inside: &Value) -> InScenario {
        let violation = &inside["violation"];
        InScenario {
            scenario: text(&inside["scenario"]),
            verdict: optional(&inside["verdict"]),
            current: inside["current"] == true,
            found: optional(&inside["found"]),
            note: optional(&inside["note"]),
            cannot_be_met: optional(&inside["cannot_be_met"]).map(|why| why.strip_prefix("it can't be met: ").unwrap_or(&why).to_string()),
            run: optional(&inside["run"]),
            ci95: pair(&inside["ci95"]),
            violation: violation.is_object().then(|| Violation {
                observation: violation["observation"].as_u64().unwrap_or_default(),
                time: text(&violation["time"]),
                object: text(&violation["object"]),
                mu: violation["mu"].as_u64().unwrap_or_default(),
                value: optional(&violation["value"]),
                class: optional(&violation["class"]),
                step: optional(&violation["step"]),
            }),
            proposed: inside["proposed"] == true,
        }
    }
}

impl ExpectationLine {
    /// It in the scenario called `name`, if it counts there.
    pub fn inside(&self, name: &str) -> Option<&InScenario> {
        self.scenarios.iter().find(|inside| inside.scenario == name)
    }

    /// What a click on its row unfolds, one line each: its source and assumptions, the run that
    /// judged it there and when, an interval against its tolerance band, where a limit was first
    /// broken, why it can't be met, and what to do. `checked_at` is when that check ended.
    pub fn details(&self, inside: &InScenario, checked_at: Option<&str>) -> Vec<String> {
        let mut details = Vec::new();
        let others: Vec<String> = self.scenarios.iter().filter(|other| other.scenario != inside.scenario).map(|other| format!("\"{}\"", other.scenario)).collect();
        if !others.is_empty() {
            details.push(format!("Counts in {} too", listed_words(&others)));
        }
        if let Some(source) = &self.source {
            details.push(format!("Source: {source}"));
        }
        if let Some(assumptions) = &self.assumptions {
            details.push(format!("Assumes: {assumptions}"));
        }
        if let Some(run) = &inside.run {
            let when = checked_at.map(|at| format!(", ended {}", when(at))).unwrap_or_default();
            details.push(format!("Judged by {run}{when}: {}", inside.verdict_text().0));
        }
        match (&inside.ci95, &self.band) {
            (Some([low, high]), Some([from, to])) => details.push(format!("95% interval {low} to {high}, against the band {from} to {to}")),
            (Some([low, high]), None) => details.push(format!("95% interval {low} to {high}")),
            (None, Some([from, to])) => details.push(format!("Met between {from} and {to}")),
            (None, None) => {}
        }
        if let Some(violation) = &inside.violation {
            details.push(capitalised(&violation.text()));
        }
        if let Some(why) = &inside.cannot_be_met {
            details.push(format!("Can't be met: {why}"));
        }
        if let Some(note) = &inside.note {
            details.push(capitalised(note));
        }
        if details.is_empty() {
            details.push("Nothing more to say until its scenario has run".to_string());
        }
        details
    }

    fn from_json(line: &Value) -> ExpectationLine {
        ExpectationLine {
            id: text(&line["id"]),
            text: text(&line["text"]),
            scenarios: line["scenarios"].as_array().into_iter().flatten().map(InScenario::from_json).collect(),
            band: pair(&line["band"]),
            source: optional(&line["source"]),
            assumptions: optional(&line["assumptions"]),
            request: optional(&line["request"]),
            replaces: optional(&line["replaces"]),
        }
    }
}

/// Two texts, such as an interval's ends.
fn pair(value: &Value) -> Option<[String; 2]> {
    match value.as_array().map(Vec::as_slice) {
        Some([low, high]) => Some([text(low), text(high)]),
        _ => None,
    }
}

/// When something happened, as `get_status` gives it, to the minute: "2026-12-01 13:11 UTC".
pub fn when(at: &str) -> String {
    let at = at.trim_end_matches('Z').replace('T', " ");
    let minute: String = at.chars().take(16).collect();
    format!("{minute} UTC")
}

pub fn capitalised(text: &str) -> String {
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
    /// The scenarios it is about, by name.
    pub scenarios: Vec<String>,
}

/// The button the next step's box offers when the move is the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextButton {
    /// Scrolls to the request's card.
    Answer(String),
    /// Runs these scenarios.
    Run(Vec<String>),
    /// Gives an undecided scenario this many runs, and runs it.
    RunMore { scenario: String, runs: u32 },
    /// Scrolls to a scenario's block, whose changed values are wrong.
    Correct(String),
    /// Opens Validate's list of the model's problems.
    ShowProblems,
    /// Scrolls to a layout rule, unfolded, by its id.
    ShowRule(String),
    /// Puts the cursor in the field for an expectation of the user's own, in one of these
    /// scenarios: the user says which, since a target meant with breakdowns is easily met without.
    AddLine(Vec<String>),
}

impl NextButton {
    pub fn label(&self) -> String {
        match self {
            NextButton::Answer(request) => format!("Answer {request}"),
            NextButton::Run(names) => match names.as_slice() {
                [one] => format!("Run \"{one}\""),
                several => format!("Run these {}", several.len()),
            },
            NextButton::RunMore { runs, .. } => format!("Run it {runs} times"),
            NextButton::Correct(name) => format!("Go to \"{name}\""),
            NextButton::ShowProblems => "Show problems".to_string(),
            NextButton::ShowRule(_) => "Show why".to_string(),
            NextButton::AddLine(scenarios) if scenarios.len() > 1 => "Add an expectation  \u{25be}".to_string(),
            NextButton::AddLine(_) => "Add an expectation".to_string(),
        }
    }
}

/// Where the open model stands.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// How many scenarios are met, such as "2 of 3 scenarios met".
    pub summary: String,
    /// How many problems the model has, which stop it running.
    pub problems: usize,
    /// The model's scenarios, in its order.
    pub scenarios: Vec<ScenarioBlock>,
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
    listed_words(&ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>())
}

/// Scenarios' names in a sentence, each in quotes.
fn named(names: &[String]) -> String {
    listed_words(&names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>())
}

/// Words in a sentence: "a", "a and b", "a, b and c".
fn listed_words(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A row of a scenario's agreed lines.
#[derive(Debug, Clone, PartialEq)]
pub enum Row<'s> {
    Line(&'s ExpectationLine, &'s InScenario),
    /// More of a request's lines, all met, folded into one row.
    More { request: String, more: usize },
}

impl Status {
    /// From `get_status`'s output.
    pub fn from_json(status: &Value) -> Status {
        let expectations: Vec<ExpectationLine> = status["expectations"].as_array().into_iter().flatten().map(ExpectationLine::from_json).collect();
        let scenarios = status["scenarios"].as_array().into_iter().flatten().map(|scenario| {
            let block = ScenarioBlock::from_json(scenario);
            ScenarioBlock { judges: expectations.iter().any(|line| line.inside(&block.name).is_some()), ..block }
        });
        let step = &status["next_step"];
        Status {
            summary: text(&status["summary"]),
            problems: status["problems"].as_u64().unwrap_or_default() as usize,
            scenarios: scenarios.collect(),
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
                    scenarios: request["scenarios"].as_array().into_iter().flatten().map(ProposedScenario::from_json).collect(),
                    removes_scenarios: texts(&request["removes_scenarios"]),
                    problems: problem_messages(&request["problems"]),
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
            expectations,
            next: text(&status["next"]),
            next_step: NextStep {
                kind: text(&step["kind"]),
                whose: text(&step["whose"]),
                agent: optional(&step["agent"]),
                requests: texts(&step["requests"]),
                lines: texts(&step["lines"]),
                scenarios: texts(&step["scenarios"]),
            },
        }
    }

    /// A check is going, so the window reads the status again until it ends.
    pub fn checking(&self) -> bool {
        self.scenarios.iter().any(|scenario| !scenario.running.is_empty())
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

    pub fn scenario(&self, name: &str) -> Option<&ScenarioBlock> {
        self.scenarios.iter().find(|scenario| scenario.name == name)
    }

    /// How many scenarios are met and what is left with the others, each part with its colour:
    /// "2 of 3 scenarios met", "1 not run yet", then how many layout rules are, as `rules` has them
    /// judged. A scenario in which nothing agreed counts isn't counted.
    pub fn headline(&self, rules: &Rules) -> Vec<(String, Tone)> {
        let judging: Vec<&ScenarioBlock> = self.scenarios.iter().filter(|scenario| scenario.judges).collect();
        let met = judging.iter().filter(|scenario| scenario.current && scenario.is_met()).count();
        let mut parts = Vec::new();
        if !judging.is_empty() {
            let count = judging.len();
            parts.push((format!("{met} of {count} scenario{} met", if count == 1 { "" } else { "s" }), if met > 0 { Tone::Met } else { Tone::Quiet }));
        } else if rules.agreed().is_empty() {
            parts.push((self.summary.clone(), Tone::Quiet));
        }
        let mut left: Vec<(String, Tone, usize)> = Vec::new();
        for scenario in judging {
            let (words, tone) = match scenario.verdict_text() {
                _ if !scenario.current && scenario.run.is_some() && scenario.problems.is_empty() && scenario.running.is_empty() => ("not run since a change".to_string(), Tone::Note),
                (_, Tone::Met) => continue,
                said => said,
            };
            match left.iter_mut().find(|(known, _, _)| *known == words) {
                Some((_, _, count)) => *count += 1,
                None => left.push((words, tone, 1)),
            }
        }
        parts.extend(left.into_iter().map(|(words, tone, count)| (format!("{count} {words}"), tone)));
        parts.extend(rules.summary());
        parts
    }

    /// The scenarios Run all runs, by name: those with a line to judge, agreed or a waiting
    /// request's draft, that can run and aren't running.
    pub fn runnable(&self) -> Vec<String> {
        let drafts = || self.requests.iter().filter(|request| request.state == "waiting").flat_map(|request| &request.drafts);
        self.scenarios
            .iter()
            .filter(|scenario| scenario.problems.is_empty() && scenario.running.is_empty())
            .filter(|scenario| scenario.judges || drafts().any(|draft| draft.inside(&scenario.name).is_some_and(|inside| !inside.proposed)))
            .map(|scenario| scenario.name.clone())
            .collect()
    }

    /// The scenarios that run by themselves as the model opens: those of `runnable` whose check
    /// isn't of the scenario as it is now.
    pub fn to_run_by_themselves(&self) -> Vec<String> {
        let due = |name: &String| self.scenario(name).is_some_and(|scenario| scenario.runs_by_itself && !scenario.current);
        self.runnable().into_iter().filter(due).collect()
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

    /// The agreed lines of the scenario called `name` as rows: not met first, then undecided, not
    /// checked as the scenario is now, met, each in the model's order. A request's met lines, all
    /// of its lines there being met, show its first line and fold the rest into one row, unless
    /// `unfolded` holds the request's id.
    pub fn rows_of(&self, name: &str, unfolded: &HashSet<String>) -> Vec<Row<'_>> {
        let lines: Vec<(&ExpectationLine, &InScenario)> = self.expectations.iter().filter_map(|line| Some((line, line.inside(name)?))).collect();
        let mut rows = Vec::new();
        for rank in [Rank::NotMet, Rank::Undecided, Rank::NotChecked] {
            rows.extend(lines.iter().filter(|(_, inside)| inside.rank() == rank).map(|(line, inside)| Row::Line(line, inside)));
        }
        let met: Vec<(&ExpectationLine, &InScenario)> = lines.iter().copied().filter(|(_, inside)| inside.rank() == Rank::Met).collect();
        // Each request's met lines together, in the order its first comes, the user's own last.
        let mut order: Vec<Option<&str>> = Vec::new();
        for (line, _) in &met {
            if !order.contains(&line.request.as_deref()) {
                order.push(line.request.as_deref());
            }
        }
        order.sort_by_key(|request| request.is_none());
        for request in order {
            let of: Vec<(&ExpectationLine, &InScenario)> = met.iter().copied().filter(|(line, _)| line.request.as_deref() == request).collect();
            let all_met = request.is_some_and(|request| lines.iter().filter(|(line, _)| line.request.as_deref() == Some(request)).all(|(_, inside)| inside.rank() == Rank::Met));
            match request {
                Some(request) if all_met && of.len() > 1 && !unfolded.contains(request) => {
                    rows.push(Row::Line(of[0].0, of[0].1));
                    rows.push(Row::More { request: request.to_string(), more: of.len() - 1 });
                }
                _ => rows.extend(of.into_iter().map(|(line, inside)| Row::Line(line, inside))),
            }
        }
        rows
    }

    /// The next step worded for the user, backticks marking what is drawn as code.
    pub fn next_words(&self) -> String {
        let step = &self.next_step;
        let requests = step.requests.join(" and ");
        let agent = step.agent.as_deref().unwrap_or("its agent");
        let scenarios = named(&step.scenarios);
        let (is, it) = if step.lines.len() == 1 { ("is", "it") } else { ("are", "them") };
        match step.kind.as_str() {
            "fix_problems" if self.problems == 1 => "Fix the model's problem: it stops the model running.".to_string(),
            "fix_problems" => format!("Fix the model's {} problems: they stop it running.", self.problems),
            "agree" => "Agree what the model must do: add an expectation of your own to a scenario, or tell an agent what you want and answer the request it proposes.".to_string(),
            // Its scenarios are at fault rather than a line of its.
            "drafts_cannot_be_met" if step.lines.is_empty() => {
                let why = step.requests.first().and_then(|id| self.request(id)?.problems.first()).cloned().unwrap_or_default();
                let next = if step.whose == "user" { "Ask for changes, or decline it.".to_string() } else { format!("Waiting for {agent} to revise it.") };
                format!("{requests} can't be accepted as it stands: {}. {next}", why.trim_end_matches('.'))
            }
            "drafts_cannot_be_met" if step.whose == "user" => {
                format!("crabsim works out that {} in {requests} can't be met as the model is: ask for changes, decline it, or change the model.", listed(&step.lines))
            }
            "drafts_cannot_be_met" => format!("Waiting for {agent} to revise {requests}: crabsim works out that {} can't be met as the model is.", listed(&step.lines)),
            "cannot_be_met" => format!("crabsim works out that {} can't be met as the model is: change the model, or change {it}.", listed(&step.lines)),
            "revise" => format!("Waiting for {agent} to revise {requests}."),
            "answer" => format!("Answer {requests}: accept if it says what you want, ask for changes, or decline it, saying why."),
            "layout_rules" => {
                let (rules, one) = if step.lines.len() == 1 { ("rule", "it") } else { ("rules", "one") };
                format!("Change the model until the layout {rules} {} {is} met, or change {it} if {one} can't be. No run is needed to tell.", listed(&step.lines))
            }
            "wait_for_check" => format!("crabsim is running {scenarios}."),
            "fix_scenario" => {
                let why = step.scenarios.first().and_then(|name| self.scenario(name)?.problems.first()).cloned().unwrap_or_default();
                format!("{scenarios} can't run: {}. Correct its changed values, or change the model so they fit.", why.trim_end_matches('.'))
            }
            "check" if step.scenarios.len() == 1 => format!("Run {scenarios}: it hasn't run as it is now."),
            "check" => format!("Run {scenarios}: they haven't run as they are now."),
            "observe_more" => {
                let what = format!("{} {is} undecided in {scenarios}", listed(&step.lines));
                match step.scenarios.iter().find_map(|name| self.scenario(name)?.to_decide()) {
                    Some(ToDecide::Runs(runs)) => format!("{what}: about {runs} runs in all would decide it."),
                    Some(ToDecide::TooClose) => format!("{what}: its figure lies too close to its limit for more runs to decide. Change the model, or the limit."),
                    _ => format!("{what}: it holds in some runs and not in others. Change the model until it holds in all, or change {it}."),
                }
            }
            "change_model" => format!("Change the model until {} {is} met in {scenarios}, or change {it} if {} can't be.", listed(&step.lines), if step.lines.len() == 1 { "it" } else { "they" }),
            "gridlock" => {
                let cycle = step.scenarios.iter().filter_map(|name| self.scenario(name)).flat_map(|scenario| &scenario.findings).find(|finding| finding.is_gridlock()).map(|finding| finding.objects.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                format!("Every expectation is met, but {scenarios} found {cycle} stuck for good, each waiting for the next. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to.")
            }
            "publish_draft" => format!("Every expectation is met in {scenarios}, but on a library draft, which can still change: publish it, then run again."),
            "done" if self.expectations.iter().any(|line| crate::layout_rules::is_rule(&line.text)) => "Nothing: every expectation is met in every scenario it counts in, and so is every layout rule.".to_string(),
            "done" => "Nothing: every expectation is met in every scenario it counts in.".to_string(),
            // A kind this window doesn't know yet: crabsim's own sentence.
            _ => capitalised(&self.next),
        }
    }

    /// The button the next step's box offers, when the move is the user's.
    pub fn next_button(&self) -> Option<NextButton> {
        let step = &self.next_step;
        match step.kind.as_str() {
            "fix_problems" => Some(NextButton::ShowProblems),
            "agree" => Some(NextButton::AddLine(self.scenarios.iter().map(|scenario| scenario.name.clone()).collect())),
            "answer" | "drafts_cannot_be_met" if step.whose == "user" => step.requests.first().cloned().map(NextButton::Answer),
            "layout_rules" => step.lines.first().cloned().map(NextButton::ShowRule),
            "check" if !step.scenarios.is_empty() => Some(NextButton::Run(step.scenarios.clone())),
            "fix_scenario" => step.scenarios.first().cloned().map(NextButton::Correct),
            "observe_more" => step.scenarios.iter().find_map(|name| match self.scenario(name)?.to_decide()? {
                ToDecide::Runs(runs) => Some(NextButton::RunMore { scenario: name.clone(), runs }),
                _ => None,
            }),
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
    if crate::layout_rules::is_rule(text) {
        return Err("This is a layout rule: it is about the model itself and counts in no scenario. Add it under Layout, above the scenarios".to_string());
    }
    // Against the model: its names, figures and states. The line alone, since checking the whole
    // model again for each letter typed takes a good part of a second on a large one.
    model.read_line(text).map(|_| ()).map_err(|why| capitalised(&why))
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
    /// The scenario in whose block it is written.
    pub within: String,
    pub text: String,
    /// The fields that write the text, none while it is written as text.
    pub fields: Option<Fields>,
    /// The scenarios it counts in, by name: at least one.
    pub scenarios: Vec<String>,
    pub source: String,
    pub assumptions: String,
}

impl LineEdit {
    /// A new line, counting in this scenario to start with.
    pub fn new(scenario: &str) -> LineEdit {
        LineEdit { within: scenario.to_string(), scenarios: vec![scenario.to_string()], fields: Some(Fields::default()), ..LineEdit::default() }
    }

    /// Whether anything is typed or chosen in it.
    pub fn begun(&self) -> bool {
        !self.text.trim().is_empty() || self.fields.as_ref().is_some_and(Fields::begun)
    }

    /// An agreed line as it is, to change in `scenario`'s block.
    pub fn of(line: &ExpectationLine, scenario: &str) -> LineEdit {
        LineEdit {
            within: scenario.to_string(),
            text: line.text.clone(),
            fields: Fields::of(&line.text).ok(),
            scenarios: line.scenarios.iter().map(|inside| inside.scenario.clone()).collect(),
            source: line.source.clone().unwrap_or_default(),
            assumptions: line.assumptions.clone().unwrap_or_default(),
        }
    }

    /// Ticks or unticks a scenario it counts in, keeping them in the model's order, `all`.
    pub fn count_in(&mut self, scenario: &str, counts: bool, all: &[String]) {
        self.scenarios = all.iter().filter(|name| if *name == scenario { counts } else { self.scenarios.contains(name) }).cloned().collect();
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
    /// The fields that write the text, none while it is written as text.
    pub fields: Option<Fields>,
    /// A layout rule's fields, for a draft that is one: none inside while it is written as text.
    pub rule: Option<Option<RuleFields>>,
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
        // What leaves it open for its orders isn't so for making MUs as fast as they leave.
        let open: Vec<String> = answer["open_orders"].as_array().into_iter().flatten().map(text).collect();
        let mut partly: Vec<String> = answer["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|source| source["reach"] == "sometimes" || (source["reach"] == "always" && source["per_hour"].is_null() && !open.iter().any(|name| source["source"] == name.as_str())))
            .map(|source| text(&source["source"]))
            .collect();
        // A Source is there once for each class it makes.
        partly.dedup();
        if !partly.is_empty() {
            words.push(format!("Only a run tells the whole mix: {} send{} MUs elsewhere too, or as fast as they leave", partly.join(", "), if partly.len() == 1 { "s" } else { "" }));
        }
        if !open.is_empty() {
            words.push(format!("Only a run tells the whole mix: {} work{} off an order list whose orders wait for a Start, or that has none yet", open.join(", "), if open.len() == 1 { "s" } else { "" }));
        }
    }
    words
}

/// What the user does in the What the model must do tab.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusAction {
    /// Answers a waiting request: `accept`, `ask_for_changes` or `decline`, with the comment typed
    /// on its card.
    Answer { request: String, answer: &'static str, comment: Option<String>, with: AcceptedWith },
    /// Runs these scenarios.
    Run(Vec<String>),
    /// Gives an undecided scenario this many runs, and runs it.
    RunMore { scenario: String, runs: u32 },
    AddScenario(ScenarioEdit),
    ChangeScenario { name: String, edit: ScenarioEdit },
    RemoveScenario(String),
    /// Gives a scenario these rows of changed values, from a row saved or taken out.
    SetRows { scenario: String, rows: Vec<ChangedValue>, saved: Option<RowPlace> },
    /// Takes a scenario, or the removal of one, out of a waiting request.
    RemoveScenarioDraft { request: String, name: String },
    ChangeDraft { request: String, id: String, was: String, text: String },
    RemoveDraft { request: String, id: String, was: String },
    AddLine(LineEdit),
    ChangeLine { id: String, edit: LineEdit },
    RemoveLine(String),
    AddRule(RuleEdit),
    ChangeRule { id: String, edit: RuleEdit },
    RemoveRequests(Vec<String>),
    /// Opens Validate's list of the model's problems, in the main window.
    ShowProblems,
    /// Selects the object on the canvas.
    Select(String),
    /// Selects these objects on the canvas and brings them all into view.
    SelectAll(Vec<String>),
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
        matches!(self, StatusAction::RemoveRequests(_) | StatusAction::RemoveLine(_) | StatusAction::RemoveScenario(_))
    }

    /// Whether it changes the model file as an ordinary change of the user's, which asks "Change
    /// anyway" while an agent holds the model. An answer and a change to a draft pass the agent's
    /// claim, being part of answering.
    pub fn takes_over(&self) -> bool {
        matches!(
            self,
            StatusAction::AddLine(_)
                | StatusAction::ChangeLine { .. }
                | StatusAction::RemoveLine(_)
                | StatusAction::AddRule(_)
                | StatusAction::ChangeRule { .. }
                | StatusAction::RunMore { .. }
                | StatusAction::AddScenario(_)
                | StatusAction::ChangeScenario { .. }
                | StatusAction::RemoveScenario(_)
                | StatusAction::SetRows { .. }
                | StatusAction::RemoveRequests(_)
        )
    }
}

/// Which row of a scenario is typed in: one it has, by its place, or a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowPlace {
    At(usize),
    New,
}

/// What a line's row in a scenario's block is folded and scrolled to by.
pub fn line_key(id: &str, scenario: &str) -> String {
    format!("line {id} in {scenario}")
}

/// What a layout rule's row in the Layout block is folded and scrolled to by.
pub fn rule_key(id: &str) -> String {
    format!("rule {id}")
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

/// What `run_scenarios` gave for a press on Run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunGiven {
    /// Each scenario's run, by name.
    pub runs: Vec<(String, String)>,
    /// The scenarios the press started a run of, the others being checked already.
    pub started: Vec<String>,
}

impl RunGiven {
    /// From `run_scenarios`' answer.
    pub fn from_json(given: &Value) -> RunGiven {
        let runs = given["runs"].as_array().into_iter().flatten().map(|run| (text(&run["scenario"]), text(&run["run"]))).collect();
        RunGiven { runs, started: texts(&given["started"]) }
    }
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
    /// line's by its id, a scenario's settings by its name.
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
    /// The line of the user's own being written.
    pub new_line: Option<LineEdit>,
    /// A scenario's name and settings being changed: the scenario and what is typed.
    pub settings: Option<(String, ScenarioEdit)>,
    /// A scenario being written.
    pub new_scenario: Option<ScenarioEdit>,
    /// The rows of changed values typed in and not saved, by scenario and place.
    pub rows: HashMap<(String, RowPlace), RowEdit>,
    /// The scenarios Run was pressed for, until the catalogue has answered.
    pub starting: HashSet<String>,
    /// Where the model stands is being worked out anew and takes a while, so what shows may be
    /// of the model before the last change.
    pub behind: bool,
    /// The scenarios folded to their header.
    pub folded: HashSet<String>,
    /// What rows are read and looked at with, for the model as it is.
    pub facts: Facts,
    /// The hash of the model file whose facts are being worked out.
    pub facts_asked: Option<String>,
    /// Rows, groups and requests unfolded, by key.
    pub unfolded: HashSet<String>,
    /// What the last action did, or why it was refused: `say` sets it.
    note: Option<String>,
    /// The scenarios the note says were checked already, if it is about that.
    checked: Vec<String>,
    /// A question waiting for the user's answer.
    pub asking: Option<Question>,
    /// The forms of lines and their examples, once `?` asked for them.
    pub syntax: Option<Result<Vec<Syntax>, String>>,
    /// The lines typed, as checked against the model.
    pub checks: LineChecks,
    /// The model's layout rules, as last judged.
    pub rules: Rules,
    /// The layout rule being written.
    pub new_rule: Option<RuleEdit>,
    /// The agreed layout rules being changed, by id.
    pub changed_rules: HashMap<String, RuleEdit>,
    /// The Layout block is folded to its header.
    pub layout_folded: bool,
    /// For each needed line checked, by its id, what the mix check found, in words.
    pub mixes: HashMap<String, Result<Vec<String>, String>>,
}

impl StatusTab {
    pub fn new() -> StatusTab {
        StatusTab::default()
    }

    /// What the last action did, or why it was refused, shown until the next one.
    pub fn say(&mut self, note: String) {
        self.note = Some(note);
        self.checked.clear();
    }

    /// What the last action did, or why it was refused.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Run was pressed: a scenario it started a run of says so in its block, and the note says
    /// which were checked already as they are, so that a press never does nothing visible.
    pub fn run_given(&mut self, given: &RunGiven, status: Option<&Status>) {
        let running = |name: &str| status.and_then(|status| status.scenario(name)).is_some_and(|scenario| !scenario.running.is_empty());
        let already: Vec<&(String, String)> = given.runs.iter().filter(|(name, _)| !given.started.contains(name) && !running(name)).collect();
        self.starting.clear();
        self.checked = already.iter().map(|(name, _)| name.clone()).collect();
        self.note = match already.as_slice() {
            [] => None,
            [(name, run)] => Some(format!("\"{name}\" was run already as it is, by {run}")),
            several => Some(format!("{} were run already as they are, by {}", named(&self.checked), listed_words(&several.iter().map(|(_, run)| run.clone()).collect::<Vec<_>>()))),
        };
    }

    /// Takes the status as read, and the note about scenarios checked already with it once one of
    /// them changed.
    pub fn follow_check(&mut self, status: &Status) {
        if !self.checked.is_empty() && self.checked.iter().any(|name| status.scenario(name).is_none_or(|scenario| !scenario.current)) {
            self.note = None;
            self.checked.clear();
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

    /// Opens it at an agreed line in a scenario it counts in, unfolded there: a verdict badge's
    /// click on the canvas. In the first such scenario when none is given.
    pub fn open_at_line(&mut self, id: &str, scenario: Option<&str>) {
        self.open();
        self.keyboard_wanted = false;
        self.scroll_to = Some(match scenario {
            Some(scenario) => {
                self.folded.remove(scenario);
                let key = line_key(id, scenario);
                self.unfolded.insert(key.clone());
                key
            }
            None => {
                self.folded.clear();
                self.layout_folded = false;
                format!("line {id}")
            }
        });
    }

    /// Opens it at an agreed layout rule, unfolded.
    pub fn open_at_rule(&mut self, id: &str) {
        self.open();
        self.keyboard_wanted = false;
        self.layout_folded = false;
        self.unfolded.insert(rule_key(id));
        self.scroll_to = Some(rule_key(id));
    }

    /// Opens the fields for a new layout rule, with the cursor in the first still to be chosen.
    pub fn want_rule(&mut self) {
        self.new_rule.get_or_insert_with(RuleEdit::begin);
        self.layout_folded = false;
        self.field_wanted = Some("new rule".to_string());
    }

    /// The pencil on an agreed layout rule: its fields.
    pub fn edit_rule(&mut self, line: &ExpectationLine) {
        self.changed_rules.insert(line.id.clone(), RuleEdit::of(line));
        self.field_wanted = Some(format!("rule {}", line.id));
    }

    /// What the layout rule written last reads, whose value now stands beside its field.
    pub fn rule_reads(&self) -> Option<(String, crabsim_model::LayoutFigure)> {
        let written = self.new_rule.iter().chain(self.changed_rules.values()).filter_map(|edit| edit.fields.as_ref());
        let drafted = self.drafts.values().filter_map(|edit| edit.rule.as_ref()?.as_ref());
        written.chain(drafted).find_map(|fields| Some((fields.subject.clone(), fields.figure?)))
    }

    /// Opens the field for an expectation of the user's own in `scenario`'s block, with the cursor
    /// in it. What was typed in another block moves here.
    pub fn want_line(&mut self, scenario: &str) {
        let mut line = self.new_line.take().filter(LineEdit::begun).unwrap_or_else(|| LineEdit::new(scenario));
        if !line.scenarios.iter().any(|name| name == scenario) {
            line.scenarios.push(scenario.to_string());
        }
        line.within = scenario.to_string();
        self.new_line = Some(line);
        self.folded.remove(scenario);
        self.line_wanted = true;
    }

    /// Opens it at a scenario's block, unfolded.
    pub fn open_at_scenario(&mut self, name: &str) {
        self.open();
        self.keyboard_wanted = false;
        self.folded.remove(name);
        self.scroll_to = Some(format!("scenario {name}"));
    }

    /// Opens the fields for a new scenario, with the cursor in its name.
    pub fn want_scenario(&mut self) {
        self.new_scenario.get_or_insert_with(ScenarioEdit::default);
        self.field_wanted = Some("new scenario".to_string());
    }

    /// Add a value: an empty row in `scenario`'s block, with the cursor in its objects.
    pub fn want_row(&mut self, scenario: &str) {
        self.rows.entry((scenario.to_string(), RowPlace::New)).or_default();
        self.field_wanted = Some(format!("row {scenario}"));
    }

    /// The row of `scenario` typed in last or being written, which the objects selected on the
    /// canvas go into: a new one if none is.
    pub fn row_for_selected(&mut self, scenario: &str) -> &mut RowEdit {
        let mut open: Vec<RowPlace> = self.rows.keys().filter(|(name, _)| name == scenario).map(|(_, place)| *place).collect();
        open.sort_by_key(|place| match place {
            RowPlace::New => usize::MAX,
            RowPlace::At(at) => *at,
        });
        let place = open.pop().unwrap_or(RowPlace::New);
        self.rows.entry((scenario.to_string(), place)).or_default()
    }

    /// Keeps what is typed in `scenario`'s rows with the row it was typed in, whose place may have
    /// changed with the model, and lets go of it where that row is gone. Gives whether any was.
    pub fn follow_rows(&mut self, scenario: &str, rows: &[ChangedValue]) -> bool {
        let moved = |edit: &RowEdit, at: usize| edit.was.as_ref().is_none_or(|was| rows.get(at) != Some(was));
        let stray: Vec<(String, RowPlace)> = self.rows.iter().filter(|((name, place), edit)| name == scenario && matches!(place, RowPlace::At(at) if moved(edit, *at))).map(|(key, _)| key.clone()).collect();
        let mut lost = false;
        for key in stray {
            let edit = self.rows.remove(&key).expect("just found");
            let now = rows.iter().position(|row| edit.was.as_ref() == Some(row)).map(|at| (scenario.to_string(), RowPlace::At(at)));
            match now.filter(|key| !self.rows.contains_key(key)) {
                Some(key) => drop(self.rows.insert(key, edit)),
                None => lost = true,
            }
        }
        lost
    }

    /// Whether something typed in `scenario`'s rows waits for Save.
    pub fn has_unsaved_rows(&self, scenario: &str) -> bool {
        self.rows.iter().any(|((name, _), edit)| name == scenario && edit.changed())
    }

    /// Whether its first control is to take the keyboard, once.
    pub fn take_keyboard_wish(&mut self) -> bool {
        std::mem::take(&mut self.keyboard_wanted)
    }

    /// Whether to scroll to what `key` names, once: a request by its id, a line by `line <id>` or
    /// its [`line_key`], a scenario's block by `scenario <name>`. It waits until that is there, as a
    /// scenario just added is once the status is read again.
    pub fn take_scroll(&mut self, key: &str) -> bool {
        let wanted = self.scroll_to.as_deref() == Some(key);
        if wanted {
            self.scroll_to = None;
        }
        wanted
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
        self.drafts.insert((request.to_string(), draft.id.clone()), DraftEdit { was: draft.text.clone(), text: draft.text.clone(), fields: Fields::of(&draft.text).ok(), rule: crate::layout_rules::is_rule(&draft.text).then(|| RuleFields::of(&draft.text)), revised: None });
        self.field_wanted = Some(format!("draft {request} {}", draft.id));
    }

    /// The pencil on an agreed line in `scenario`'s block: its fields.
    pub fn edit_line(&mut self, line: &ExpectationLine, scenario: &str) {
        self.lines.insert(line.id.clone(), LineEdit::of(line, scenario));
        self.field_wanted = Some(format!("change {}", line.id));
    }

    /// The pencil on a scenario: its name and settings.
    pub fn edit_settings(&mut self, name: &str, edit: ScenarioEdit) {
        self.settings = Some((name.to_string(), edit));
        self.folded.remove(name);
        self.field_wanted = Some(format!("scenario {name}"));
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
            StatusAction::AddLine(_) => self.new_line = None,
            StatusAction::ChangeLine { id, .. } => {
                self.lines.remove(id);
            }
            StatusAction::AddRule(_) => self.new_rule = None,
            StatusAction::ChangeRule { id, .. } => drop(self.changed_rules.remove(id)),
            StatusAction::AddScenario(edit) => {
                self.new_scenario = None;
                self.scroll_to = Some(format!("scenario {}", edit.name.trim()));
            }
            StatusAction::ChangeScenario { name, edit } => {
                self.settings = None;
                self.renamed(name, edit.name.trim());
            }
            StatusAction::RemoveScenario(name) => {
                self.settings = None;
                self.rows.retain(|(scenario, _), _| scenario != name);
                self.new_line = self.new_line.take().filter(|line| line.within != *name);
            }
            StatusAction::SetRows { scenario, saved: Some(place), .. } => {
                self.rows.remove(&(scenario.clone(), *place));
            }
            _ => {}
        }
    }

    /// A scenario got another name: what is typed and folded in its block goes with it.
    fn renamed(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        let typed: Vec<(String, RowPlace)> = self.rows.keys().filter(|(name, _)| name == from).cloned().collect();
        for key in typed {
            let edit = self.rows.remove(&key).expect("just found");
            self.rows.insert((to.to_string(), key.1), edit);
        }
        if self.folded.remove(from) {
            self.folded.insert(to.to_string());
        }
        let lines = self.new_line.iter_mut().chain(self.lines.values_mut());
        lines.flat_map(|line| line.scenarios.iter_mut().chain([&mut line.within])).filter(|name| *name == from).for_each(|name| *name = to.to_string());
    }

    /// Another model opened: what was typed and unfolded for the last one goes.
    pub fn another_model(&mut self) {
        let mut rules = std::mem::take(&mut self.rules);
        rules.another_model();
        *self = StatusTab { rules, ..StatusTab::new() };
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
