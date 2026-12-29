//! An MU's decisions as an object window shows them (ADR 0030's decision record, spec issue 162's
//! PR 6), with no egui types: the latest first, each as a heading, the line that held, what it
//! read and its answer, worded with the open model's names.

use crabsim::decisions::Made;
use crabsim_model::{DecisionNames, DecisionWords};

/// One decision as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// When, where and by what, such as `00:12:05 at Split, by rules, line 2`.
    pub heading: String,
    /// The line that held, as the model writes it.
    pub line: Option<String>,
    /// What it read, each with what it found.
    pub read: Vec<String>,
    /// What it answered, and where the MU went, such as `to Line B, and it went to Line B`.
    pub answer: String,
}

/// How many decisions an object window shows for an MU: the picture keeps the latest of each MU.
pub const SHOWN: usize = crabsim::picture::DECISIONS_KEPT;

/// The MU's decisions, the latest first, worded with `names`.
pub fn shown(made: &[Made], names: &DecisionNames) -> Vec<Shown> {
    made.iter().rev().take(SHOWN).map(|made| words(&names.words(made))).collect()
}

fn words(words: &DecisionWords) -> Shown {
    let by = match words.by {
        "rules" => "by rules",
        "process_time" => "by process-time lines",
        "process_time_code" => "its process time by code",
        "strategy" => "by its own strategy",
        _ => "by code",
    };
    let heading = match &words.line {
        Some((number, _)) => format!("{} at {}, {by}, line {number}", crabsim::time::format_time_exact(words.time), words.object),
        None if matches!(words.by, "code" | "process_time_code" | "strategy") => format!("{} at {}, {by}", crabsim::time::format_time_exact(words.time), words.object),
        None => format!("{} at {}, {by}, no line held", crabsim::time::format_time_exact(words.time), words.object),
    };
    // A rule's reading begins with its line's number, which the heading and the line give here.
    let read = words.read.iter().map(|read| read.split_once(": ").filter(|(line, _)| line.starts_with("line ")).map_or(read.as_str(), |(_, what)| what).to_string()).collect();
    let answer = match &words.went_to {
        Some(went) => format!("{}, and it went to {went}", words.answer),
        None if matches!(words.by, "process_time" | "process_time_code") => words.answer.clone(),
        None => format!("{}: it hasn't gone yet", words.answer),
    };
    Shown { heading, line: words.line.as_ref().map(|(_, text)| text.clone()), read, answer }
}

/// What an object window says when it has nothing to show for an MU.
pub fn none(mu: u32) -> String {
    format!(
        "Nothing has decided anything for MU {mu} yet. Every object passing it on decides, by its own strategy, rules or code, and the window records it while a run is animated or stepped, not while it races."
    )
}
