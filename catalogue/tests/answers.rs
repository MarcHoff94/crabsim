//! An agent learning of the user's answers (ADR 0030, amended on 2026-11-28; spec issue 172, PR 2),
//! through `call(name, JSON)`: `wait_for_answer` returns as soon as the user answers one of the
//! agent's requests, or after its time saying it still waits, renewing the agent's claim, and
//! `get_status` lists the answers the agent hasn't seen. Each answer reaches its agent once.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Source every 10 s, Press A 8 s, then a Drain.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

struct Both {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Both {
    fn new(name: &str) -> Both {
        Both::with_timeout(name, crabsim_catalogue::EDIT_TIMEOUT)
    }

    /// With claims lasting `timeout` unused.
    fn with_timeout(name: &str, timeout: Duration) -> Both {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = agent_named(&folder, "test-harness", timeout);
        agent.call("claim_model", json!({ "path": "line.json", "goal": "agree what the line must do", "doing": "proposing" })).unwrap();
        agent
            .call("edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "keep the press busy", "drafts": [
                { "id": "busy", "text": "Press A.working_share since start >= 70%" }
            ] }] }))
            .unwrap();
        Both { folder, user, agent }
    }

    fn answer(&self, request: &str, answer: &str, comment: Option<&str>) {
        let mut input = json!({ "path": "line.json", "request": request, "answer": answer });
        if let Some(comment) = comment {
            input["comment"] = json!(comment);
        }
        self.user.call("answer_request", input).unwrap_or_else(|error| panic!("{error}"));
    }

    fn wait(&self, catalogue: &Catalogue, seconds: f64) -> Value {
        let output = catalogue.call("wait_for_answer", json!({ "path": "line.json", "wait_s": seconds })).unwrap_or_else(|error| panic!("{error}"));
        common::assert_fits_its_schema(catalogue, "wait_for_answer", &output);
        output
    }

    fn status(&self, catalogue: &Catalogue) -> Value {
        let status = catalogue.call("get_status", json!({ "path": "line.json", "full": true })).unwrap();
        common::assert_fits_its_schema(catalogue, "get_status", &status);
        status
    }
}

fn agent_named(folder: &TempFolder, name: &str, timeout: Duration) -> Catalogue {
    let mut settings = Settings::new(&folder.path, Source::Mcp);
    settings.edit_timeout = timeout;
    let agent = Catalogue::open(settings).unwrap();
    agent.set_client_name(name);
    agent
}

/// The answers in an output, each as (request, answer or note, comment).
fn answers(output: &Value) -> Vec<(String, String, String)> {
    output["answers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|answer| (answer["request"].as_str().unwrap().to_string(), answer["answer"].as_str().unwrap_or("note").to_string(), answer["comment"].as_str().unwrap_or_default().to_string()))
        .collect()
}

#[test]
fn waiting_returns_as_soon_as_the_user_answers() {
    let both = Both::new("answers-soon");
    // A second request still waits for the user after the first is answered, so only the answer
    // ends the wait.
    both.agent
        .call("edit_model", json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "ship 300 an hour", "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h" }] }] }))
        .unwrap();
    let folder = both.folder.path.clone();
    let answering = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let user = Catalogue::open(Settings::new(&folder, Source::Cli)).unwrap();
        user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "ask_for_changes", "comment": "make it 75%" })).unwrap();
    });
    let started = Instant::now();
    let output = both.wait(&both.agent, 30.0);
    let waited = started.elapsed();
    answering.join().unwrap();
    assert!(waited < Duration::from_secs(10), "returned on the answer, after {waited:?}");
    assert!(waited >= Duration::from_millis(300), "not before it, after {waited:?}");
    assert_eq!(answers(&output), [("r1".to_string(), "ask_for_changes".to_string(), "make it 75%".to_string())]);
    assert_eq!(output["answers"][0]["state"], json!("waiting"), "waiting for its agent to revise it");
    assert_eq!(output["answered"], json!(true));
    assert!(output["next"].as_str().unwrap().contains("revise r1"), "{output:#}");
    assert_eq!(output["waiting"], json!(["r2"]), "r1 waits for its agent now");
    assert!(output["next"].as_str().unwrap().contains("r2 still waits for the user's answer"), "{output:#}");
}

#[test]
fn an_answer_given_before_waiting_comes_at_once_and_only_once() {
    let both = Both::new("answers-before");
    both.answer("r1", "accept", Some("good"));
    let started = Instant::now();
    let output = both.wait(&both.agent, 30.0);
    assert!(started.elapsed() < Duration::from_secs(5), "at once");
    assert_eq!(answers(&output), [("r1".to_string(), "accept".to_string(), "good".to_string())]);
    assert_eq!(output["answers"][0]["state"], json!("accepted"));
    assert!(output["next"].as_str().unwrap().contains("r1 is accepted"), "{output:#}");
    // Seen, it doesn't come again, and with nothing waiting for the user there is nothing to wait for.
    let started = Instant::now();
    let again = both.wait(&both.agent, 30.0);
    assert!(started.elapsed() < Duration::from_secs(5), "nothing to wait for, so at once");
    assert_eq!(again["answered"], json!(false));
    assert!(answers(&again).is_empty());
    assert!(again["next"].as_str().unwrap().contains("none of your requests waits"), "{again:#}");
}

#[test]
fn waiting_ends_after_its_time_saying_it_still_waits_and_keeps_the_claim() {
    // Claims lasting a second unused: only renewing it while waiting keeps it over three.
    let both = Both::with_timeout("answers-time", Duration::from_secs(1));
    let started = Instant::now();
    let output = both.wait(&both.agent, 3.0);
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(2900) && waited < Duration::from_secs(8), "waited {waited:?}");
    assert_eq!(output["answered"], json!(false));
    assert_eq!(output["waiting"], json!(["r1"]));
    assert_eq!(output["claim"], json!("renewed"));
    assert!(output["next"].as_str().unwrap().contains("still waiting for the user's answer to r1"), "{output:#}");
    // Another catalogue sweeping the edit state finds the claim still held.
    let editors = both.user.call("get_editors", json!({ "path": "line.json" })).unwrap();
    assert_eq!(editors["files"][0]["claim"]["client"], json!("test-harness"), "{editors:#}");
    assert!(both.agent.call("edit_model", json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "7" }] })).is_ok());
}

#[test]
fn get_status_lists_unseen_answers_and_the_users_draft_changes_to_their_agent_alone() {
    let both = Both::new("answers-status");
    let other = agent_named(&both.folder, "other-harness", crabsim_catalogue::EDIT_TIMEOUT);
    // The user changes a draft, which its agent is told of.
    both.user.set_take_over(true);
    both.user
        .call("edit_model", json!({ "path": "line.json", "changes": [{ "change": "set_draft", "request": "r1", "id": "busy", "text": "Press A.working_share since start >= 75%" }] }))
        .unwrap();
    both.user.set_take_over(false);
    let status = both.status(&both.agent);
    let unseen = status["unseen_answers"].as_array().unwrap();
    assert_eq!(unseen.len(), 1, "{status:#}");
    assert_eq!(unseen[0]["request"], json!("r1"));
    assert!(unseen[0].get("answer").is_none(), "the user's change, a note");
    assert!(unseen[0]["comment"].as_str().unwrap().contains("75%"), "{unseen:#?}");
    assert!(status["next"].as_str().unwrap().contains("wait_for_answer"), "{status:#}");
    // Listed once: get_status and wait_for_answer don't give it again.
    assert_eq!(both.status(&both.agent)["unseen_answers"], json!([]));
    both.answer("r1", "decline", Some("not now"));
    // The user sees no unseen answers of their own, nor does an agent that didn't write it.
    assert!(both.status(&both.user).get("unseen_answers").is_none_or(|unseen| unseen == &json!([])));
    assert!(both.status(&other)["unseen_answers"] == json!([]));
    let output = both.wait(&both.agent, 30.0);
    assert_eq!(answers(&output), [("r1".to_string(), "decline".to_string(), "not now".to_string())]);
    assert!(output["next"].as_str().unwrap().contains("r1 is declined"), "{output:#}");
}

#[test]
fn a_cancelled_wait_ends_giving_nothing_so_the_answer_comes_with_the_next_call() {
    let both = Both::new("answers-cancelled");
    let cancelled = AtomicBool::new(false);
    let started = Instant::now();
    let (output, waited) = std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            let output = both.agent.call_cancellable("wait_for_answer", json!({ "path": "line.json", "wait_s": 20 }), &|| cancelled.load(Ordering::Relaxed));
            (output, started.elapsed())
        });
        // The agent's harness gives up on the call, such as when its user presses Esc, and the
        // user answers a moment later.
        std::thread::sleep(Duration::from_millis(300));
        cancelled.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(700));
        both.answer("r1", "accept", Some("good"));
        // Long enough for a wait still running to take the answer.
        std::thread::sleep(Duration::from_millis(700));
        waiting.join().unwrap()
    });
    let refused = output.expect_err("a cancelled wait gives nothing");
    assert_eq!(refused.kind, ErrorKind::Cancelled, "{refused}");
    assert!(waited < Duration::from_secs(10), "it ended on being cancelled, not after its time: {waited:?}");
    // The answer the agent never received comes with its next call.
    let status = both.status(&both.agent);
    assert_eq!(status["unseen_answers"][0]["answer"], json!("accept"), "{status:#}");
}

#[test]
fn only_an_agent_waits_for_an_answer() {
    let both = Both::new("answers-user");
    let refused = both.user.call("wait_for_answer", json!({ "path": "line.json" })).unwrap_err();
    assert!(refused.message.contains("for an agent"), "{refused}");
    let refused = both.agent.call("wait_for_answer", json!({ "path": "line.json", "wait_s": 0 })).unwrap_err();
    assert!(refused.message.contains("wait_s"), "{refused}");
}

/// A user catalogue whose sweep drops claims unused for `timeout`, as the agent's does.
fn user_with_timeout(folder: &TempFolder, timeout: Duration) -> Catalogue {
    let mut settings = Settings::new(&folder.path, Source::Cli);
    settings.edit_timeout = timeout;
    Catalogue::open(settings).unwrap()
}

/// What `take_answers` gives, checked against its schema.
fn take(catalogue: &Catalogue, agent: &str) -> Value {
    let output = catalogue.call("take_answers", json!({ "path": "line.json", "agent": agent })).unwrap_or_else(|error| panic!("{error}"));
    common::assert_fits_its_schema(catalogue, "take_answers", &output);
    output
}

/// crabsim's chat hosting the agent gives it the user's answers as a message of its own (spec
/// issue 174, PR 2): it takes them for the agent, as given, so neither wait_for_answer nor
/// get_status gives them again, and each answer still reaches the agent once.
#[test]
fn a_host_takes_its_agents_answers_once_and_the_agent_isnt_given_them_again() {
    let both = Both::new("answers-host");
    both.answer("r1", "accept", Some("good"));
    let taken = take(&both.user, "test-harness");
    assert_eq!(answers(&taken), [("r1".to_string(), "accept".to_string(), "good".to_string())]);
    assert_eq!(taken["answers"][0]["state"], json!("accepted"));
    assert!(taken["next"].as_str().unwrap().contains("r1 is accepted"), "{taken:#}");
    assert!(answers(&take(&both.user, "test-harness")).is_empty(), "taken once");
    assert_eq!(both.status(&both.agent)["unseen_answers"], json!([]), "the agent was given it by its host");
    let started = Instant::now();
    let waited = both.wait(&both.agent, 30.0);
    assert!(started.elapsed() < Duration::from_secs(5), "nothing waits for the user, so at once");
    assert_eq!(waited["answered"], json!(false));
}

#[test]
fn a_host_takes_nothing_its_agent_was_given_already() {
    let both = Both::new("answers-host-late");
    both.answer("r1", "decline", Some("not now"));
    assert_eq!(both.status(&both.agent)["unseen_answers"].as_array().unwrap().len(), 1, "given through get_status");
    let taken = take(&both.user, "test-harness");
    assert!(answers(&taken).is_empty(), "{taken:#}");
    assert!(taken["next"].as_str().unwrap().contains("none of"), "{taken:#}");
}

#[test]
fn only_the_user_takes_answers_and_only_those_of_the_agent_named() {
    let both = Both::new("answers-host-whose");
    let refused = both.agent.call("take_answers", json!({ "path": "line.json", "agent": "test-harness" })).expect_err("an agent waits with wait_for_answer");
    assert!(refused.message.contains("only for the user"), "{}", refused.message);
    both.answer("r1", "accept", None);
    assert!(answers(&take(&both.user, "other-harness")).is_empty(), "another agent's answers aren't its own");
    let waited = both.wait(&both.agent, 30.0);
    assert_eq!(answers(&waited), [("r1".to_string(), "accept".to_string(), String::new())], "still its own agent's to be given");
}

/// The claim of an agent whose request waits for the user's answer lasts while the user reads,
/// however long, so an agent in crabsim's chat that ended its turn keeps the file (spec issue 172's
/// user story 9, and spec issue 174's PR 2). Once the request is answered it lapses as any unused
/// claim does.
#[test]
fn a_claim_lasts_while_a_request_of_its_agent_waits_for_the_user() {
    let timeout = Duration::from_millis(400);
    let both = Both::with_timeout("answers-claim-lasts", timeout);
    let user = user_with_timeout(&both.folder, timeout);
    let holder = |user: &Catalogue| user.call("get_editors", json!({ "path": "line.json" })).unwrap()["files"][0]["claim"]["client"].clone();
    std::thread::sleep(timeout * 3);
    assert_eq!(holder(&user), json!("test-harness"), "r1 waits for the user, so the claim lasts");
    std::thread::sleep(timeout * 3);
    assert_eq!(holder(&user), json!("test-harness"), "for as long as it waits");
    both.answer("r1", "ask_for_changes", Some("make it 75%"));
    std::thread::sleep(timeout * 3);
    assert_eq!(holder(&user), Value::Null, "waiting for its agent now, the unused claim lapses");
}

#[test]
fn a_claim_of_an_agent_whose_requests_dont_wait_for_the_user_lapses_as_before() {
    let timeout = Duration::from_millis(400);
    let both = Both::with_timeout("answers-claim-lapses", timeout);
    both.answer("r1", "accept", None);
    let user = user_with_timeout(&both.folder, timeout);
    std::thread::sleep(timeout * 3);
    assert_eq!(user.call("get_editors", json!({ "path": "line.json" })).unwrap()["files"], json!([]));
}

/// In the owner's battery trials (2026-12-02) an agent copied a model to try a variant, and crabsim's
/// chat told it the user had just accepted the copy's `r1`, which the user had accepted long before
/// in the original: what the agent was given was kept by file, and a copy started with none. What
/// the user said in the original is never new in a copy, given yet or not; the original still gives
/// its own, and what the user says in the copy afterwards is new.
#[test]
fn a_copy_of_a_model_brings_none_of_the_users_answers_as_new() {
    let both = Both::new("answers-copied");
    both.answer("r1", "accept", Some("good"));
    both.agent.call("copy_model", json!({ "from": "line.json", "to": "variant.json" })).unwrap();
    let take_from = |path: &str| both.user.call("take_answers", json!({ "path": path, "agent": "test-harness" })).unwrap();
    assert!(answers(&take_from("variant.json")).is_empty(), "the user answered the original, not the copy");
    let status = both.agent.call("get_status", json!({ "path": "variant.json", "full": true })).unwrap();
    assert_eq!(status["unseen_answers"], json!([]), "{status:#}");
    assert_eq!(answers(&take_from("line.json")).len(), 1, "the original still gives its own answer once");

    both.agent.call("claim_model", json!({ "path": "variant.json", "goal": "try a variant", "doing": "proposing" })).unwrap();
    both.agent
        .call("edit_model", json!({ "path": "variant.json", "changes": [{ "change": "add_request", "words": "a faster press", "drafts": [
            { "id": "faster", "text": "Press A.working_share since start >= 75%" }
        ] }] }))
        .unwrap();
    both.user.call("answer_request", json!({ "path": "variant.json", "request": "r2", "answer": "decline", "comment": "no" })).unwrap();
    assert_eq!(answers(&take_from("variant.json")), [("r2".to_string(), "decline".to_string(), "no".to_string())], "said in the copy, so new");
}
