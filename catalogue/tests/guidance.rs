//! Guidance where agents can't miss it (spec issue 251, PR 3): while nothing is agreed about a
//! model and no request waits, an agent's write_model, edit_model, run_commands and start_run say
//! to read get_status and propose a request, and an agent writing expectations into the file is
//! shown the add_request change that would propose them.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use serde_json::json;

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

fn agent(folder: &TempFolder) -> Catalogue {
    let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "build the line", "doing": "building" })).unwrap();
    agent
}

fn next_of(output: &serde_json::Value) -> Option<&str> {
    output.get("next").and_then(serde_json::Value::as_str)
}

#[test]
fn while_nothing_is_agreed_an_agents_changes_and_runs_say_to_propose_a_request() {
    let folder = TempFolder::new("guidance-next");
    let agent = agent(&folder);
    let written = agent.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    assert!(next_of(&written).is_some_and(|next| next.contains("get_status") && next.contains("add_request")), "{written}");
    let edited = common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "move_instance", "name": "Out", "position": { "x": 30, "y": 0 } }] })).unwrap();
    assert!(next_of(&edited).is_some(), "{edited}");
    let ran = agent.call("run_commands", json!({ "path": "line.json", "commands": "move Out by 1 0" })).unwrap();
    assert!(next_of(&ran).is_some(), "{ran}");
    let started = common::call(&agent, "start_run", json!({ "model": "line.json", "length": "1h", "observations": 1 })).unwrap();
    assert!(next_of(&started).is_some(), "{started}");

    // Once a request waits for the user, nothing is added.
    let proposed = common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "the press must keep up", "drafts": [{ "text": "Press A.working_share since start <= 90%" }] }] }))
        .unwrap();
    assert_eq!(next_of(&proposed), None, "{proposed}");
    let started = common::call(&agent, "start_run", json!({ "model": "line.json", "length": "1h", "observations": 1 })).unwrap();
    assert_eq!(next_of(&started), None, "{started}");
    agent.wait_for_runs();
}

#[test]
fn the_user_is_never_told_what_to_do_next() {
    let folder = TempFolder::new("guidance-user");
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    let written = user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    assert_eq!(next_of(&written), None, "{written}");
}

#[test]
fn an_agent_writing_expectations_into_the_file_is_shown_the_request_that_proposes_them() {
    let folder = TempFolder::new("guidance-proposal");
    let agent = agent(&folder);
    agent.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    // add_expectations isn't offered an agent whose profile doesn't name it (spec issue 353, PR
    // E4); called anyway, it shows the request that proposes the same lines.
    let refused = agent.call("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "Press A.working_share since start >= 70%", "scenarios": ["Without breakdowns"], "source": "the line's spec" }] })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotAllowed, "{refused}");
    let (_, call) = refused.message.split_once("instead: add_request ").unwrap_or_else(|| panic!("{refused}"));
    let call: serde_json::Value = serde_json::from_str(call).unwrap_or_else(|error| panic!("{error}: {call}"));
    assert_eq!(call["drafts"], json!([{ "text": "Press A.working_share since start >= 70%", "scenarios": ["Without breakdowns"], "source": "the line's spec" }]));
    assert!(agent.call("add_request", call).is_ok(), "the call shown goes through as it is");
}

#[test]
fn a_whole_model_adding_expectations_is_refused_showing_the_request() {
    let folder = TempFolder::new("guidance-proposal-written");
    let agent = agent(&folder);
    agent.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    let mut written: serde_json::Value = serde_json::from_str(LINE).unwrap();
    written["expectations"] = json!([{ "id": "e1", "text": "Press A.working_share since start >= 70%", "stage": "validation" }]);
    let refused = agent.call("write_model", json!({ "path": "line.json", "text": written.to_string(), "overwrite": true })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Agreed, "{refused}");
    let (_, change) = refused.message.split_once("by answering it: add_request ").unwrap_or_else(|| panic!("{refused}"));
    let change: serde_json::Value = serde_json::from_str(change).unwrap_or_else(|error| panic!("{error}: {change}"));
    assert_eq!(change["drafts"], json!([{ "text": "Press A.working_share since start >= 70%", "scenarios": ["With breakdowns"] }]));
}
