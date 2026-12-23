//! An agent learning of the user's answers (ADR 0030 as amended, spec issue 172, PR 2):
//! `wait_for_answer` returns as soon as the user answers one of the calling agent's requests, or
//! after its time saying it still waits, renewing the agent's claim while it waits, and
//! `get_status` lists the answers the agent hasn't been given. What an agent is given is what the
//! user said in its requests' threads: the answers, and the notes of the user's changes to a
//! waiting request's drafts. Each reaches its agent once, by the agent's name, as requests name
//! their agent.

use crate::editing::ClaimRenewal;
use crate::error::{ErrorKind, OperationError};
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{Answer, Model, RequestState, Said, WaitingFor};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<WaitForAnswer>(), entry::<TakeAnswers>()]
}

/// How long `wait_for_answer` waits when not told: a couple of minutes, shorter than most
/// harnesses let a tool call run.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(120);

/// The longest `wait_for_answer` waits.
pub const LONGEST_WAIT: Duration = Duration::from_secs(600);

/// How often a wait looks at the model file for an answer.
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// How often a wait reads the file even if its size and modified time look the same, in case they
/// didn't change with it.
const READ_EVERY: Duration = Duration::from_secs(2);

/// Something the user said in one of the agent's requests that the agent hadn't been given.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NewAnswer {
    /// The request, such as `r1`.
    pub request: String,
    /// When the user said it, UTC.
    pub at: String,
    /// The user's answer: accept, ask_for_changes or decline. Left out for a note of what the user
    /// changed in the request's drafts before answering.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// The user's comment or reason, or what the note says the user changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The request's state now: waiting (for your revision, after asking for changes, or still for
    /// the user's answer, after a change of the user's), accepted or declined.
    pub state: RequestState,
}

/// What the user said, as an agent is given it once: its time and words.
fn fingerprint(said: &Said) -> String {
    let answer = said.answer.map_or("note", Answer::name);
    let text = format!("{}|{answer}|{}", said.at, said.comment.as_deref().unwrap_or_default());
    crate::edit::hash(&text).chars().take(16).collect()
}

/// The user's answers and changes in `agent`'s requests in `model`, the file at `path`, that the
/// agent hadn't been given, now kept as given.
pub(crate) fn take_unseen(catalogue: &Catalogue, path: &str, model: &Model, agent: &str) -> Result<Vec<NewAnswer>, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    let mut editing = catalogue.editing()?;
    let seen = editing.seen(&key, agent);
    let mut kept = BTreeMap::new();
    let mut new = Vec::new();
    for request in model.requests.iter().filter(|request| request.agent.as_deref() == Some(agent)) {
        let given = seen.get(&request.id).cloned().unwrap_or_default();
        let mut now_given = Vec::new();
        for said in request.thread.iter().filter(|said| said.by_user()) {
            let print = fingerprint(said);
            if !given.contains(&print) {
                new.push(NewAnswer { request: request.id.clone(), at: said.at.clone(), answer: said.answer, comment: said.comment.clone(), state: request.state });
            }
            now_given.push(print);
        }
        if !now_given.is_empty() {
            kept.insert(request.id.clone(), now_given);
        }
    }
    editing.set_seen(&key, agent, kept);
    Ok(new)
}

/// Keeps everything the user said in `model`'s requests as given to each request's agent at `key`,
/// a copy's path: the user said it in the file copied, so it is never new in the copy, given there
/// yet or not, while that file still gives its own.
pub(crate) fn keep_as_given(editing: &mut crate::editing::Editing, key: &str, model: &Model) {
    let mut by_agent: BTreeMap<&str, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for request in &model.requests {
        let Some(agent) = request.agent.as_deref() else { continue };
        let said: Vec<String> = request.thread.iter().filter(|said| said.by_user()).map(fingerprint).collect();
        if !said.is_empty() {
            by_agent.entry(agent).or_default().insert(request.id.clone(), said);
        }
    }
    for (agent, seen) in by_agent {
        editing.set_seen(key, agent, seen);
    }
}

/// `agent`'s requests in `model` waiting for the user's answer.
pub(crate) fn waiting_for_user(model: &Model, agent: &str) -> Vec<String> {
    model.requests.iter().filter(|request| request.agent.as_deref() == Some(agent) && request.waiting_for() == Some(WaitingFor::User)).map(|request| request.id.clone()).collect()
}

/// What the agent does next with what it was given, or with nothing.
fn next(answers: &[NewAnswer], waiting: &[String]) -> String {
    if answers.is_empty() {
        return if waiting.is_empty() {
            "none of your requests waits for the user's answer: get_status says what to do next".to_string()
        } else {
            format!("still waiting for the user's answer to {}: call wait_for_answer again, or go on building meanwhile", waiting.join(", "))
        };
    }
    let mut steps: Vec<String> = answers
        .iter()
        .map(|said| {
            let comment = said.comment.as_deref().unwrap_or_default();
            let id = &said.request;
            match said.answer {
                None => format!("the user changed {id}: {comment}"),
                Some(Answer::Accept) if comment.is_empty() => format!("{id} is accepted: its drafts are agreed lines now, so build the model to them, then check it with run_scenarios"),
                Some(Answer::Accept) => format!("{id} is accepted, saying \"{comment}\": its drafts are agreed lines now, so build the model to them, then check it with run_scenarios"),
                Some(Answer::AskForChanges) => format!("revise {id} as the user asked: \"{comment}\" (revise_request, add_draft, set_draft, remove_draft); it then waits for the user's answer again"),
                Some(Answer::Decline) => format!("{id} is declined: \"{comment}\". It stays as the record: don't propose it again without a new reason, and tell your user"),
            }
        })
        .collect();
    // A request answered since a change is answered: what's waited for is said once.
    steps.dedup();
    let mut said = steps.join("; then ");
    if !waiting.is_empty() {
        said += &format!(". {} still waits for the user's answer", waiting.join(", "));
    }
    said
}

// --- wait_for_answer ---

pub struct WaitForAnswer;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitForAnswerInput {
    /// The model file, in the models folder, such as `line.json`.
    pub path: String,
    /// How long to wait at most, in seconds: 120 if left out, at most 600. Give less if your
    /// harness cuts a tool call short sooner.
    pub wait_s: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
pub struct WaitForAnswerOutput {
    pub path: String,
    /// The user answered or changed something in one of your requests since you were last told.
    pub answered: bool,
    /// What the user said in your requests that you hadn't been given, oldest first: each answer
    /// and each change the user made to your drafts. Each is given once, here or in get_status.
    pub answers: Vec<NewAnswer>,
    /// Your requests still waiting for the user's answer, by id.
    pub waiting: Vec<String>,
    /// How long it waited, in seconds.
    pub waited_s: f64,
    /// Your claim on the file: renewed while waiting, paused while the user holds the file, or
    /// not_held.
    pub claim: ClaimRenewal,
    /// What to do next, in a sentence.
    pub next: String,
}

/// The size and modified time of the file at `path`, which change when it is written.
fn stamp(catalogue: &Catalogue, path: &str) -> Option<(u64, Option<std::time::SystemTime>)> {
    let metadata = std::fs::metadata(catalogue.folder().model_file(path).ok()?).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

impl Operation for WaitForAnswer {
    const NAME: &'static str = "wait_for_answer";
    const DESCRIPTION: &'static str = "Waits for the user's answer to your requests in a model file (ADR 0030): returns as soon as the user accepts, asks for changes to or declines one of your requests, or changes one of its drafts, with what they said, or after `wait_s` seconds (120 if left out) saying it still waits. Call it after asking the user to answer a request, instead of asking the user to confirm in chat: the user answers in crabsim's window or with `crabsim answer`. It returns at once with anything you hadn't been told yet, and when none of your requests waits for the user. Your claim on the file is renewed while it waits, so it lasts while the user reads. It changes nothing in the model. get_status lists the same answers you haven't been given; each reaches you once.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = WaitForAnswerInput;
    type Output = WaitForAnswerOutput;

    fn run(catalogue: &Catalogue, input: WaitForAnswerInput) -> Result<WaitForAnswerOutput, OperationError> {
        Self::run_cancellable(catalogue, input, &|| false)
    }

    /// Ends at once when its caller gives up, before it takes anything as given: the harness
    /// would never pass on what it took, such as an answer the user gave after the agent's user
    /// pressed Esc.
    fn run_cancellable(catalogue: &Catalogue, input: WaitForAnswerInput, cancelled: &dyn Fn() -> bool) -> Result<WaitForAnswerOutput, OperationError> {
        if catalogue.source().is_user() {
            return Err(OperationError::invalid_input(format!("`{}` is for an agent waiting for the user's answer to its requests: you answer them, with answer_request", Self::NAME)));
        }
        let wait = match input.wait_s {
            None => DEFAULT_WAIT,
            Some(seconds) if seconds > 0.0 && seconds <= LONGEST_WAIT.as_secs_f64() => Duration::from_secs_f64(seconds),
            Some(seconds) => return Err(OperationError::invalid_input(format!("`wait_s` is {seconds}: give more than 0 and at most {} seconds", LONGEST_WAIT.as_secs()))),
        };
        let path = input.path;
        let agent = catalogue.client_name();
        let key = crate::editing::key_of(catalogue, &path)?;
        let renew = || -> Result<ClaimRenewal, OperationError> { Ok(catalogue.editing()?.renew_claim(&key)) };
        // Renewed often enough that it never lapses while waiting, however short claims last.
        let renew_every = (catalogue.edit_timeout() / 3).clamp(Duration::from_millis(100), Duration::from_secs(60));
        let started = Instant::now();
        let deadline = started + wait;
        renew()?;
        let mut renewed = started;
        let mut looked: Option<(Option<(u64, Option<std::time::SystemTime>)>, Instant)> = None;
        let (answers, waiting) = loop {
            if cancelled() {
                return Err(OperationError::new(
                    ErrorKind::Cancelled,
                    "the wait was cancelled before the user answered, so it gave nothing: anything the user says comes with your next wait_for_answer or get_status",
                ));
            }
            let now = Instant::now();
            let stamp = stamp(catalogue, &path);
            let read_again = looked.as_ref().is_none_or(|(seen, at)| *seen != stamp || now.duration_since(*at) >= READ_EVERY);
            if read_again {
                looked = Some((stamp, now));
                let (_, text) = read_file(catalogue, &path)?;
                let (model, _) = crabsim_model::load_what_can_be_read(&text);
                let answers = take_unseen(catalogue, &path, &model, &agent)?;
                let waiting = waiting_for_user(&model, &agent);
                if !answers.is_empty() || waiting.is_empty() || now >= deadline {
                    break (answers, waiting);
                }
            } else if now >= deadline {
                let (_, text) = read_file(catalogue, &path)?;
                break (Vec::new(), waiting_for_user(&crabsim_model::load_what_can_be_read(&text).0, &agent));
            }
            if now.duration_since(renewed) >= renew_every {
                renew()?;
                renewed = now;
            }
            std::thread::sleep(LOOK_EVERY.min(deadline.saturating_duration_since(now)).max(Duration::from_millis(10)));
        };
        let claim = renew()?;
        Ok(WaitForAnswerOutput {
            path,
            answered: !answers.is_empty(),
            next: next(&answers, &waiting),
            answers,
            waiting,
            waited_s: (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
            claim,
        })
    }
}

// --- take_answers ---

pub struct TakeAnswers;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TakeAnswersInput {
    /// The model file, in the models folder, such as `line.json`.
    pub path: String,
    /// The agent, by the name its requests give it, such as `claude-code`.
    pub agent: String,
}

#[derive(Serialize, JsonSchema)]
pub struct TakeAnswersOutput {
    pub path: String,
    pub agent: String,
    /// What the user said in the agent's requests that it hadn't been given, oldest first, now
    /// kept as given to it.
    pub answers: Vec<NewAnswer>,
    /// The agent's requests still waiting for the user's answer, by id.
    pub waiting: Vec<String>,
    /// What the agent does next with what it is given, in a sentence addressed to it.
    pub next: String,
}

impl Operation for TakeAnswers {
    const NAME: &'static str = "take_answers";
    const DESCRIPTION: &'static str = "For a front-end hosting an agent, such as crabsim's chat (spec issue 174): takes what the user said in the agent's requests in a model file that the agent hadn't been given, the answers and notes of the user's changes to drafts, as given to it, so the front-end passes them on as a message of its own and neither wait_for_answer nor get_status gives them again. `agent` is the name the requests give their agent. The user's alone.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = TakeAnswersInput;
    type Output = TakeAnswersOutput;

    fn run(catalogue: &Catalogue, input: TakeAnswersInput) -> Result<TakeAnswersOutput, OperationError> {
        if !catalogue.source().is_user() {
            return Err(OperationError::invalid_input(format!("`{}` is for the user's front-end hosting an agent: as an agent, wait for the user's answer with wait_for_answer", Self::NAME)));
        }
        let (_, text) = read_file(catalogue, &input.path)?;
        let (model, _) = crabsim_model::load_what_can_be_read(&text);
        let answers = take_unseen(catalogue, &input.path, &model, &input.agent)?;
        let waiting = waiting_for_user(&model, &input.agent);
        Ok(TakeAnswersOutput { next: next(&answers, &waiting), path: input.path, agent: input.agent, answers, waiting })
    }
}
