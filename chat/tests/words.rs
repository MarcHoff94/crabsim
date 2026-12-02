//! crabsim's operations in crabsim's words, as the chat's tool call lines show them.

use crabsim_chat::words;
use serde_json::json;

/// What `words` says for an operation it doesn't know.
const UNWORDED: &str = "crabsim: ";

#[test]
fn every_operation_an_agent_is_offered_has_crabsims_own_words() {
    let unworded: Vec<&str> = crabsim_catalogue::Catalogue::all_operations()
        .into_iter()
        .filter(|operation| !operation.user_only)
        .map(|operation| operation.name)
        .filter(|name| words::line(name, &json!({ "path": "line.json" }), None).starts_with(UNWORDED))
        .collect();
    assert!(unworded.is_empty(), "the chat would show these as `{UNWORDED}…`: word them in chat/src/words.rs: {unworded:?}");
}

#[test]
fn reading_the_decision_record_says_whose_decisions() {
    assert_eq!(words::line("get_decisions", &json!({ "run": "run-3", "mu": 329 }), Some(true)), "Read MU 329's decisions in run-3");
    assert_eq!(words::line("get_decisions", &json!({ "run": "run-3", "object": "Split" }), None), "Read Split's decisions in run-3");
    assert_eq!(words::line("get_decisions", &json!({ "run": "run-3" }), None), "Read the decisions in run-3");
}

#[test]
fn waiting_for_the_users_answer_says_it_waits_while_it_runs() {
    let input = json!({ "path": "line.json", "wait_s": 120 });
    assert_eq!(words::line("wait_for_answer", &input, None), "Wait for your answer to the requests in line.json");
    assert_eq!(words::line("wait_for_answer", &input, Some(true)), "Waited for your answer to the requests in line.json");
}

#[test]
fn reading_the_model_file_format_names_its_topic() {
    assert_eq!(words::line("model_file_format", &json!({}), Some(true)), "Read the model file format");
    assert_eq!(words::line("model_file_format", &json!({ "topic": "mu_classes" }), Some(true)), "Read the model file format on mu classes");
}
