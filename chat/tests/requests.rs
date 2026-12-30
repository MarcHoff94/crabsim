//! Requests as cards in the chat (ADR 0031, spec issue 174, PR 2): a request of the hosted agent's
//! waiting for the user's answer is a card in the conversation with Accept, Ask for changes and
//! Decline, and the user's answer reaches the agent once, through its own `wait_for_answer` or as
//! a turn crabsim sends. The conversation is plain state: what the catalogue says (`get_status`,
//! `get_editors`, `take_answers`) is given to it as JSON, as the window gives it. No Node, login
//! or tokens.

use crabsim_chat::{Answer, Attached, Conversation, Entry, Operations, Recording, Replay, RequestCard, Project, Setup, Standing};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn replay(name: &str) -> (Conversation, Replay) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(name);
    let setup = Setup { project: Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: std::env::temp_dir() }, mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: crabsim_catalogue::first_message(), profile: None };
    (Conversation::new(setup), Replay::new(Recording::read(&path).unwrap()))
}

/// Answers the permission card open now with `choice`.
fn allow(conversation: &mut Conversation, choice: usize) {
    let at = *conversation.open_permissions().first().expect("a permission card is open");
    conversation.answer(at, choice).unwrap();
}

/// A request as `get_status` gives it.
fn request(id: &str, agent: &str, waiting_for: Option<&str>, state: &str, drafts: &[(&str, &str)], thread: Value) -> Value {
    let mut request = json!({
        "id": id,
        "words": format!("the user's words for {id}"),
        "agent": agent,
        "restatement": format!("{id} restated"),
        "state": state,
        "drafts": drafts.iter().map(|(id, text)| json!({ "id": id, "text": text, "current": false, "scenarios": [{ "scenario": "Without breakdowns", "current": false }] })).collect::<Vec<_>>(),
        "thread": thread,
    });
    if let Some(waiting_for) = waiting_for {
        request["waiting_for"] = json!(waiting_for);
    }
    request
}

fn status(requests: Vec<Value>) -> Value {
    json!({ "path": "line.json", "summary": "nothing agreed yet", "requests": requests })
}

/// The cards in the conversation, in order.
fn cards(conversation: &Conversation) -> Vec<(usize, &RequestCard)> {
    conversation.entries().iter().enumerate().filter_map(|(at, entry)| if let Entry::Request(card) = entry { Some((at, card)) } else { None }).collect()
}

fn told(conversation: &Conversation) -> Vec<&str> {
    conversation.entries().iter().filter_map(|entry| if let Entry::Crabsim(text) = entry { Some(text.as_str()) } else { None }).collect()
}

/// `take_answers`' output for one answer of the user's.
fn taken(request: &str, answer: &str, comment: &str, next: &str) -> Value {
    json!({ "path": "line.json", "agent": "claude-code", "answers": [{ "request": request, "at": "2026-11-30T12:00:00Z", "answer": answer, "comment": comment, "state": "waiting" }], "waiting": [], "next": next })
}

fn nothing_taken() -> Value {
    json!({ "path": "line.json", "agent": "claude-code", "answers": [], "waiting": [], "next": "none of your requests waits for the user's answer: get_status says what to do next" })
}

fn note() -> String {
    Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: std::env::temp_dir() }.note()
}

#[test]
fn the_note_tells_the_agent_that_the_user_answers_on_cards_and_crabsim_sends_the_answer() {
    let note = note();
    assert!(note.contains("card"), "{note}");
    assert!(note.contains("end your turn"), "{note}");
    assert!(note.contains("[crabsim]"), "{note}");
}

#[test]
fn the_note_asks_the_agent_to_answer_each_message_sent_while_it_worked() {
    let note = note();
    // Issue 233: an agent read a steered message, never answered it, and the user asked again.
    assert!(note.contains("while you work"), "{note}");
    assert!(note.contains("answer each one"), "{note}");
}

#[test]
fn a_request_of_the_agents_is_a_card_and_its_answer_reaches_the_agent_once() {
    a_request_is_a_card_and_its_answer_reaches_the_agent_once("requests-operations.acp");
}

#[test]
fn a_request_made_by_edit_model_in_an_earlier_conversation_is_a_card_too() {
    a_request_is_a_card_and_its_answer_reaches_the_agent_once("requests.acp");
}

/// The agent proposes r1, waits for the answer and is given it; proposes r2 and ends its turn;
/// the user asks for changes on its card and crabsim sends the answer: in `recording`, whose calls
/// are the change operations or edit_model batches before them.
fn a_request_is_a_card_and_its_answer_reaches_the_agent_once(recording: &str) {
    let (mut conversation, mut replay) = replay(recording);
    replay.exchange(&mut conversation).unwrap();
    conversation.send("Keep the press busy");
    // The claim, allowed for the conversation, and the request, allowed once.
    replay.exchange(&mut conversation).unwrap();
    allow(&mut conversation, 1);
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.claims_to_read(), ["line.json"], "the window reads who holds it, to learn the agent's name");
    assert!(conversation.claims_to_read().is_empty(), "once");
    conversation.learn_agent("claude-code");
    assert!(conversation.take_reading(), "a name learnt has the requests read");
    allow(&mut conversation, 0);
    // Its wait for the answer begins: the requests are read, so the card shows while it waits.
    // The request done, the wait's call, its permission, allowed by crabsim as it only reads, and
    // the wait running.
    replay.agent_lines(&mut conversation, 4).unwrap();
    assert!(conversation.working());
    assert_eq!(conversation.files(), ["line.json"]);
    assert!(conversation.take_reading(), "a wait for the user's answer has the requests read");
    assert!(!conversation.take_reading(), "once");
    conversation.read_requests(
        "line.json",
        &status(vec![
            request("r1", "claude-code", Some("user"), "waiting", &[("busy", "Press A.working_share since start >= 70%")], json!([])),
            // Another agent's request isn't this conversation's to show.
            request("r0", "other-harness", Some("user"), "waiting", &[("x", "Press A.mus since start >= 1")], json!([])),
        ]),
    );
    let shown = cards(&conversation);
    assert_eq!(shown.len(), 1, "r1 alone: {shown:#?}");
    let (at, card) = shown[0];
    assert_eq!(at, conversation.entries().len() - 1, "under the wait's line");
    assert!(matches!(&conversation.entries()[at - 1], Entry::Tool(call) if call.id == "toolu_22"));
    assert_eq!((card.path.as_str(), card.id.as_str(), card.standing.clone()), ("line.json", "r1", Standing::Waiting));
    assert_eq!(card.origin(), "\"the user's words for r1\"");
    assert_eq!(card.restatement.as_deref(), Some("r1 restated"));
    assert_eq!(card.drafts.iter().map(|draft| draft.text.as_str()).collect::<Vec<_>>(), ["Press A.working_share since start >= 70%"]);
    assert_eq!(conversation.waiting_cards(), [at]);
    // Read again unchanged, it is the same card.
    conversation.read_requests("line.json", &status(vec![request("r1", "claude-code", Some("user"), "waiting", &[("busy", "Press A.working_share since start >= 70%")], json!([]))]));
    assert_eq!(cards(&conversation).len(), 1);

    // The user accepts on the card while the agent waits: its wait takes the answer, so crabsim
    // sends nothing in the turn.
    conversation.card_answered(at, Answer::Accept, Some("good".to_string())).unwrap();
    assert_eq!(cards(&conversation)[0].1.standing, Standing::Answered { answer: Answer::Accept, comment: Some("good".to_string()) });
    assert!(conversation.waiting_cards().is_empty());
    assert!(conversation.card_answered(at, Answer::Decline, Some("no".to_string())).is_err(), "answered once");
    assert!(!conversation.ready_for_answers(), "while the agent works, its own wait or reading takes the answer");
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.working(), "the turn ended");
    assert!(conversation.take_delivery(), "at the end of a turn, the answers it wasn't given are asked for");
    assert!(!conversation.tell(&[nothing_taken()]), "its wait took the answer, so nothing is sent");
    assert!(told(&conversation).is_empty());

    // Next it proposes r2 and ends its turn.
    conversation.send("And ship 300 an hour");
    replay.exchange(&mut conversation).unwrap();
    allow(&mut conversation, 0);
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.working());
    assert!(conversation.take_reading(), "the turn ended");
    let r2 = || request("r2", "claude-code", Some("user"), "waiting", &[("out", "model.throughput_per_hour since start >= 300/h")], json!([]));
    let accepted = request("r1", "claude-code", None, "not_met_yet", &[("busy", "Press A.working_share since start >= 70%")], json!([{ "at": "t", "by": "user", "answer": "accept", "comment": "good" }]));
    conversation.read_requests("line.json", &status(vec![accepted.clone(), r2()]));
    let shown = cards(&conversation);
    assert_eq!(shown.len(), 2);
    let (r2_at, card) = shown[1];
    assert_eq!((card.id.as_str(), r2_at), ("r2", conversation.entries().len() - 1), "under the agent's message");
    assert!(matches!(&conversation.entries()[r2_at - 1], Entry::Agent { text, .. } if text.starts_with("r2 waits")));
    assert_eq!(shown[0].1.standing, Standing::Answered { answer: Answer::Accept, comment: Some("good".to_string()) }, "r1's card keeps its answer");

    // The user asks for changes on r2's card: with the agent waiting for the user, crabsim sends
    // the answer as a turn of its own, with what the catalogue says to do next.
    conversation.card_answered(r2_at, Answer::AskForChanges, Some("make it 320".to_string())).unwrap();
    assert!(conversation.take_delivery(), "an answer on a card is passed on at once while the agent waits");
    assert!(conversation.tell(&[taken("r2", "ask_for_changes", "make it 320", "revise r2 as the user asked: \"make it 320\"")]));
    assert!(conversation.working(), "a turn of its own");
    let said = told(&conversation);
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("[crabsim]"), "{}", said[0]);
    assert!(said[0].contains("line.json") && said[0].contains("revise r2 as the user asked: \"make it 320\""), "{}", said[0]);
    replay.exchange(&mut conversation).unwrap();
    allow(&mut conversation, 0);
    replay.finished(&mut conversation).unwrap();

    // Revised, r2 waits for the user again: a new card, the first keeping what the user said.
    let asked = json!([{ "at": "t1", "by": "user", "answer": "ask_for_changes", "comment": "make it 320" }, { "at": "t2", "by": "claude-code", "comment": "changed out" }]);
    conversation.read_requests("line.json", &status(vec![accepted, request("r2", "claude-code", Some("user"), "waiting", &[("out", "model.throughput_per_hour since start >= 320/h")], asked)]));
    let shown = cards(&conversation);
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[1].1.standing, Standing::Answered { answer: Answer::AskForChanges, comment: Some("make it 320".to_string()) });
    assert_eq!((shown[2].1.id.as_str(), shown[2].1.standing.clone()), ("r2", Standing::Waiting));
    assert_eq!(shown[2].1.drafts[0].text, "model.throughput_per_hour since start >= 320/h");
}

#[test]
fn a_card_follows_its_request_answered_elsewhere_changed_or_gone() {
    let (mut conversation, mut replay) = replay("requests.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.learn_agent("claude-code");
    let r1 = |text: &str, waiting_for: Option<&str>, state: &str, thread: Value| request("r1", "claude-code", waiting_for, state, &[("busy", text)], thread);
    conversation.read_requests("line.json", &status(vec![r1("Press A.working_share since start >= 70%", Some("user"), "waiting", json!([]))]));
    // The user changes its draft in the Status tab while it waits: the card is revised, and a new
    // one shows it as it is now.
    conversation.read_requests("line.json", &status(vec![r1("Press A.working_share since start >= 75%", Some("user"), "waiting", json!([{ "at": "t", "by": "user", "comment": "changed busy" }]))]));
    let shown = cards(&conversation);
    assert_eq!(shown.iter().map(|(_, card)| card.standing.clone()).collect::<Vec<_>>(), [Standing::Revised, Standing::Waiting]);
    // Declined in the Status tab: the card says so.
    conversation.read_requests(
        "line.json",
        &status(vec![r1("Press A.working_share since start >= 75%", None, "declined", json!([{ "at": "t", "by": "user", "comment": "changed busy" }, { "at": "t2", "by": "user", "answer": "decline", "comment": "not now" }]))]),
    );
    assert_eq!(cards(&conversation)[1].1.standing, Standing::Answered { answer: Answer::Decline, comment: Some("not now".to_string()) });
    // A request the agent removes while it waits: its card says it is gone.
    conversation.read_requests("line.json", &status(vec![request("r3", "claude-code", Some("user"), "waiting", &[], json!([]))]));
    conversation.read_requests("line.json", &status(vec![]));
    assert_eq!(cards(&conversation).last().unwrap().1.standing, Standing::Gone);
    assert!(conversation.waiting_cards().is_empty());
}

#[test]
fn no_card_shows_before_the_window_learns_the_agents_name_and_a_refused_answer_shows_on_its_card() {
    let (mut conversation, mut replay) = replay("requests.acp");
    replay.exchange(&mut conversation).unwrap();
    let waiting = status(vec![request("r1", "claude-code", Some("user"), "waiting", &[("busy", "Press A.working_share since start >= 70%")], json!([]))]);
    conversation.read_requests("line.json", &waiting);
    assert!(cards(&conversation).is_empty(), "whose requests are the agent's is known from its claim");
    conversation.learn_agent("claude-code");
    conversation.read_requests("line.json", &waiting);
    let at = cards(&conversation)[0].0;
    conversation.card_refused(at, "`r1` replaces `e1`, which is no longer agreed".to_string());
    let card = &cards(&conversation)[0].1;
    assert_eq!(card.standing, Standing::Waiting, "still to answer");
    assert_eq!(card.refusal.as_deref(), Some("`r1` replaces `e1`, which is no longer agreed"));
    assert!(Answer::AskForChanges.needs_comment() && Answer::Decline.needs_comment() && !Answer::Accept.needs_comment());
    assert_eq!([Answer::Accept, Answer::AskForChanges, Answer::Decline].map(Answer::name), ["accept", "ask_for_changes", "decline"]);
}

/// The owner's test of 2026-12-14: an agent crabsim started is known by the name it was given
/// (ADR 0033), so a request it made through the CLI in its shell, which the chat sees only as a
/// command, is still its own. The file the command names is read for its requests, and the user's
/// answer in What the model must do goes to it as a turn of crabsim's own, so it carries on.
#[test]
fn an_answer_reaches_an_agent_that_made_its_request_through_the_cli() {
    let (mut conversation, mut replay) = replay("cli-request.acp");
    conversation.set_agent_name("claude-code");
    assert_eq!(conversation.agents(), ["claude-code"], "known by its name from the start, with no claim to read");
    assert!(conversation.may_have_requests());
    replay.exchange(&mut conversation).unwrap();
    conversation.send("Keep the press busy");
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.working(), "it made its request and ended its turn");
    assert_eq!(conversation.files(), ["line.json"], "named by its shell's `crabsim call`");
    assert!(conversation.take_reading(), "the turn ended");
    conversation.read_requests("line.json", &status(vec![request("r1", "claude-code", Some("user"), "waiting", &[("busy", "Press A.working_share since start >= 70%")], json!([]))]));
    assert_eq!(conversation.waiting_cards().len(), 1, "its card shows");
    assert!(conversation.ready_for_answers() && conversation.take_delivery(), "nothing to give at the turn's end");
    assert!(!conversation.tell(&[nothing_taken()]));

    // Accepted in What the model must do: read again, and given to the agent as a turn.
    conversation.answered_elsewhere("line.json");
    assert!(conversation.take_reading());
    assert!(conversation.ready_for_answers() && conversation.take_delivery());
    assert!(conversation.tell(&[taken("r1", "accept", "good", "build the model to r1's lines, then check it")]));
    assert!(conversation.working(), "the agent carries on");
    replay.finished(&mut conversation).unwrap();
    assert_eq!(told(&conversation).len(), 1);
}

/// An answer given in a file none of the agent's calls named, such as one it changed through a
/// command the chat doesn't read, still reaches it: the file answered in is one it works on.
#[test]
fn the_file_answered_in_is_one_the_agent_works_on() {
    let (mut conversation, mut replay) = replay("requests.acp");
    conversation.set_agent_name("claude-code");
    replay.exchange(&mut conversation).unwrap();
    assert!(conversation.files().is_empty());
    conversation.answered_elsewhere("line.json");
    assert_eq!(conversation.files(), ["line.json"]);
    assert!(conversation.ready_for_answers() && conversation.take_delivery());
}

/// The open model and the selection go with a message, as the chips under the field show them,
/// as a block of crabsim's own before the user's words, and the message shows what went with it.
#[test]
fn the_open_model_and_the_selection_go_with_a_message() {
    let (mut conversation, mut replay) = replay("attached.acp");
    replay.exchange(&mut conversation).unwrap();
    let attached = Attached { model: Some("line.json".to_string()), objects: vec!["Press A".to_string(), "Mill".to_string()] };
    assert_eq!(attached.said().as_deref(), Some("[crabsim] In crabsim's window the user has line.json open, with Press A and Mill selected."));
    conversation.send_attached("Make them faster", &attached);
    replay.exchange(&mut conversation).unwrap();
    assert!(matches!(conversation.entries().iter().find(|entry| matches!(entry, Entry::User { .. })), Some(Entry::User { attached: shown, .. }) if *shown == attached));
    conversation.send_attached("And the Drain?", &Attached { model: Some("line.json".to_string()), objects: Vec::new() });
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(Attached::default().said(), None);
    conversation.send("Thanks");
    replay.finished(&mut conversation).unwrap();
}
