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

#[test]
fn a_change_operation_is_worded_as_the_change_history_words_it() {
    let connect = json!({ "path": "line.json", "connections": [{ "from": "Split", "to": "Mill 2" }, { "from": "Mill 2", "to": "Out" }] });
    assert_eq!(words::line("connect", &connect, Some(true)), "Changed line.json: connect Split > Mill 2; connect Mill 2 > Out");
    assert_eq!(words::asking("connect", &connect), "Change line.json?");
    assert_eq!(words::details("connect", &connect), ["connect Split > Mill 2", "connect Mill 2 > Out"]);
    // As edit_model's changes are, which a conversation recorded before still has.
    let batch = json!({ "path": "line.json", "changes": [{ "change": "connect", "from": "Split", "to": "Mill 2" }, { "change": "connect", "from": "Mill 2", "to": "Out" }] });
    assert_eq!(words::line("edit_model", &batch, Some(true)), words::line("connect", &connect, Some(true)));
    // `null` restores what is inherited.
    let restored = json!({ "path": "line.json", "values": [{ "name": "Mill 2", "attribute": "process_time", "value": null }] });
    let restoring = json!({ "path": "line.json", "changes": [{ "change": "restore_inheritance", "target": { "instance": "Mill 2" }, "attribute": "process_time" }] });
    assert_eq!(words::details("set_instance_values", &restored), words::details("edit_model", &restoring));
    // A list in a draft file is shown by its fields: only the call reads the file.
    let drafted = json!({ "path": "line.json", "file": "connections.json" });
    assert_eq!(words::details("connect", &drafted), ["path: line.json", "file: connections.json"]);
}

#[test]
fn a_layouts_change_names_its_drawings_and_what_is_set() {
    let input = json!({ "path": "layouts/hall 3.json", "remove_drawings": ["old.dxf"], "drawings": [{ "file": "hall.dxf", "from": "hall.dxf", "strength": "40%" }] });
    assert_eq!(words::line("set_layout", &input, Some(true)), "Changed layouts/hall 3.json: remove the drawing old.dxf; set the drawing hall.dxf from=hall.dxf strength=40%");
    assert_eq!(words::details("set_layout", &input), ["remove the drawing old.dxf", "set the drawing hall.dxf from=hall.dxf strength=40%"]);
    assert_eq!(words::line("get_layouts", &json!({}), Some(true)), "Read the layouts");
    assert_eq!(words::line("read_drawing", &json!({ "path": "layouts/hall 3.json" }), Some(true)), "Read the drawing of layouts/hall 3.json");
    assert_eq!(words::line("read_drawing", &json!({ "path": "layouts/hall 3.json", "pillars": ["Pillars"] }), Some(true)), "Looked for the hall in the drawing of layouts/hall 3.json");
    let used = json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 4, "y": 2.5 } });
    assert_eq!(words::line("use_layout", &used, Some(true)), "Changed line.json: stand in the layout hall 3 at 4 2.5");
}
