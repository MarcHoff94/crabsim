//! Requests as cards in the chat (ADR 0031, spec issue 174, PR 2; requests as ADR 0030 amends
//! them): a request of the hosted agent's waiting for the user's answer is a card with Accept, Ask
//! for changes and Decline, read from `get_status` as the window gives it. A card keeps what the
//! user said on it, or says the request was revised further down or is gone, so the conversation
//! reads as it happened. What crabsim tells the agent of the user's answers, from `take_answers`,
//! is worded here too.

use serde_json::Value;

/// The user's answer to a waiting request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Takes the whole request: its drafts become agreed lines.
    Accept,
    /// Its agent revises it as the comment says, and it waits again.
    AskForChanges,
    /// It stays as the record, declined for the comment's reason.
    Decline,
}

impl Answer {
    /// As the catalogue's `answer_request` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Answer::Accept => "accept",
            Answer::AskForChanges => "ask_for_changes",
            Answer::Decline => "decline",
        }
    }

    pub fn read(name: &str) -> Option<Answer> {
        [Answer::Accept, Answer::AskForChanges, Answer::Decline].into_iter().find(|answer| answer.name() == name)
    }

    /// Its button's label.
    pub fn label(self) -> &'static str {
        match self {
            Answer::Accept => "Accept",
            Answer::AskForChanges => "Ask for changes",
            Answer::Decline => "Decline",
        }
    }

    /// Asking for changes says which, and declining says why.
    pub fn needs_comment(self) -> bool {
        self != Answer::Accept
    }

    /// As the card says it was given, such as "You asked for changes".
    pub fn given(self) -> &'static str {
        match self {
            Answer::Accept => "You accepted",
            Answer::AskForChanges => "You asked for changes",
            Answer::Decline => "You declined",
        }
    }
}

/// A draft line of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftLine {
    pub id: String,
    pub text: String,
    /// The scenarios it counts in, by name (ADR 0043).
    pub scenarios: Vec<String>,
    /// The agreed line it replaces, by id.
    pub replaces: Option<String>,
    /// Why crabsim works out without a run that it can't be met, or contradicts another.
    pub cannot_be_met: Option<String>,
}

/// A scenario a request proposes (ADR 0043).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioLine {
    pub name: String,
    /// How it runs and its changed values, in words.
    pub text: String,
    /// The scenario it takes the place of, by name: its own when it changes that one.
    pub replaces: Option<String>,
}

/// Where a card's request stands, as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Waiting for the user's answer: the card offers the three answers.
    Waiting,
    /// Answered, on this card or elsewhere, such as the Status tab.
    Answered { answer: Answer, comment: Option<String> },
    /// Changed while it waited: a newer card further down shows it as it is.
    Revised,
    /// No longer in the model file.
    Gone,
}

/// A request as a card in the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestCard {
    /// The model file, as the agent named it.
    pub path: String,
    pub id: String,
    /// The agent that wrote it, by the name its requests give it.
    pub agent: String,
    /// The user's own words, when the user asked for it.
    pub words: Option<String>,
    /// Why, when it is the agent's own suggestion.
    pub reason: Option<String>,
    pub restatement: Option<String>,
    /// What it asks of the libraries, worded: to publish, such as "Publish module `sorting` as
    /// library `sorting`, version 2", to use a library version, or the right to edit a draft.
    pub publish: Option<String>,
    pub drafts: Vec<DraftLine>,
    /// The agreed lines its drafts remove, by id.
    pub removes: Vec<String>,
    /// The scenarios it proposes, new or changed.
    pub scenarios: Vec<ScenarioLine>,
    /// The model's scenarios it removes, by name.
    pub removes_scenarios: Vec<String>,
    pub standing: Standing,
    /// Why crabsim refused the user's answer on it, such as the request having changed meanwhile.
    pub refusal: Option<String>,
    /// What it asks, to tell a changed request from the one on the card.
    signature: String,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn optional(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

/// A request's publish entry as `get_status` gives it, worded for the user.
pub fn publish_words(publish: &Value) -> Option<String> {
    let (library, version) = (publish["library"].as_str()?, publish["version"].as_u64()?);
    if let Some(from) = publish["from"].as_str() {
        return Some(format!("Publish the model's draft of library `{from}` as `{library}`, a new library of its own, for every model to use, and move the model to it"));
    }
    Some(match publish["module"].as_str() {
        Some(module) => format!("Publish module `{module}` as library `{library}`, version {version}, for every model to use"),
        None => format!("Publish the model's draft of library `{library}` as version {version}, for every model to use, and move the model to it"),
    })
}

/// What a request asks of the libraries, worded for the user: publishing, using a library
/// version, the right to edit a library's draft or throwing one away, or importing libraries (ADR 0040).
pub fn library_words(request: &Value) -> Option<String> {
    if let Some(words) = publish_words(&request["publish"]) {
        return Some(words);
    }
    let using = &request["use_library"];
    if let (Some(library), Some(version)) = (using["library"].as_str(), using["version"].as_u64()) {
        let answers: Vec<String> = using["versions"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(meeting, choice)| match choice.as_u64() {
                Some(version) => format!("version {version} of `{meeting}` for all"),
                None => format!("every version of `{meeting}`"),
            })
            .collect();
        let answered = if answers.is_empty() { String::new() } else { format!(", keeping {}", answers.join(" and ")) };
        return Some(format!("Use library `{library}`, version {version}, in the model{answered}"));
    }
    let import = &request["import_library"];
    if let Some(file) = import["file"].as_str() {
        let choices: Vec<String> = import["clashes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|clash| {
                let (library, version) = (clash["library"].as_str()?, clash["version"].as_u64()?);
                let choice = match clash["choice"].as_str()? {
                    "keep_both" => "keep both",
                    "replace" => "replace the installed one",
                    _ => "use the installed one",
                };
                Some(format!("`{library}` version {version}: {choice}"))
            })
            .collect();
        let chosen = if choices.is_empty() { String::new() } else { format!(", where installed versions differ: {}", choices.join("; ")) };
        return Some(format!("Import the libraries of `{file}` into crabsim{chosen}"));
    }
    if let Some(library) = request["discard_library_draft"]["library"].as_str() {
        return Some(format!("Throw away the model's draft of library `{library}`, and go back to the version it started from"));
    }
    let library = request["grant"]["library"].as_str()?;
    Some(format!("Let the agent edit the model's draft of library `{library}` while it holds the model"))
}

impl RequestCard {
    /// A card for a request as `get_status` gives it, in the file at `path`.
    pub fn from_status(path: &str, request: &Value) -> RequestCard {
        let names = |list: &Value| -> Vec<String> { list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
        // A line counts in one or more scenarios, and why it can't be met may differ between them.
        let cannot_be_met = |draft: &Value| draft["scenarios"].as_array().into_iter().flatten().find_map(|judged| optional(&judged["cannot_be_met"]));
        let drafts: Vec<DraftLine> = request["drafts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|draft| DraftLine { id: text(&draft["id"]), text: text(&draft["text"]), scenarios: draft["scenarios"].as_array().into_iter().flatten().map(|judged| text(&judged["scenario"])).collect(), replaces: optional(&draft["replaces"]), cannot_be_met: cannot_be_met(draft) })
            .collect();
        let removes = names(&request["removes"]);
        let removes_scenarios = names(&request["removes_scenarios"]);
        let scenarios: Vec<ScenarioLine> = request["scenarios"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|proposal| ScenarioLine { name: text(&proposal["scenario"]["name"]), text: crabsim_catalogue::scenario_words(&proposal["scenario"]), replaces: optional(&proposal["replaces"]) })
            .collect();
        let signature = serde_json::json!([request["words"], request["reason"], request["restatement"], request["publish"], request["use_library"], request["grant"], request["import_library"], request["discard_library_draft"], drafts.iter().map(|draft| serde_json::json!([draft.id, draft.text, draft.scenarios, draft.replaces])).collect::<Vec<_>>(), removes, request["scenarios"], removes_scenarios]).to_string();
        RequestCard {
            path: path.to_string(),
            id: text(&request["id"]),
            agent: text(&request["agent"]),
            words: optional(&request["words"]),
            reason: optional(&request["reason"]),
            restatement: optional(&request["restatement"]),
            publish: library_words(request),
            drafts,
            removes,
            scenarios,
            removes_scenarios,
            standing: if waits_for_user(request) { Standing::Waiting } else { answered(request).unwrap_or(Standing::Gone) },
            refusal: None,
            signature,
        }
    }

    /// The user's words in quotes, or the agent's own suggestion with its reason.
    pub fn origin(&self) -> String {
        match (&self.words, &self.reason) {
            (Some(words), _) => format!("\"{words}\""),
            (None, Some(reason)) => format!("{}'s own suggestion: {reason}", if self.agent.is_empty() { "The agent" } else { &self.agent }),
            (None, None) => String::new(),
        }
    }

    pub fn waits(&self) -> bool {
        self.standing == Standing::Waiting
    }

    /// It asks what `other` asks: the same words, restatement, drafts and removals.
    pub fn asks_as(&self, other: &RequestCard) -> bool {
        self.signature == other.signature
    }
}

/// A request waits for the user's answer.
pub fn waits_for_user(request: &Value) -> bool {
    request["state"] == "waiting" && request["waiting_for"] == "user"
}

/// The user's latest answer in a request's thread.
pub fn answered(request: &Value) -> Option<Standing> {
    let said = request["thread"].as_array()?.iter().rev().find(|said| said["by"] == "user" && said["answer"].is_string())?;
    Some(Standing::Answered { answer: Answer::read(said["answer"].as_str()?)?, comment: optional(&said["comment"]) })
}

/// What crabsim tells the agent of what the user said in its requests, from `take_answers`'
/// outputs, one per model file: none when nothing was taken.
pub fn told(taken: &[Value]) -> Option<String> {
    let files: Vec<String> = taken
        .iter()
        .filter(|output| output["answers"].as_array().is_some_and(|answers| !answers.is_empty()))
        .map(|output| format!("In {}: {}.", text(&output["path"]), text(&output["next"]).trim_end_matches('.')))
        .collect();
    if files.is_empty() {
        return None;
    }
    Some(format!("[crabsim] The user answered your requests. {}", files.join(" ")))
}
