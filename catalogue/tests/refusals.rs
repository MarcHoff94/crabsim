//! Refusals that point and problems grouped (spec issue 258, PR 2), through `call(name, JSON)`:
//! a refused batch names the change behind each problem and behind touching what the user
//! agreed, and an agent gets the same problem about many instances as one, unless it asks for
//! `full`. An agent's changes are saved whatever problems they leave (spec issue 353, PR E4), so
//! refusals for problems are the user's, who keeps *no new problems*.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use serde_json::{json, Value};

/// Source every 10 s, Press A 8 s, then a Drain.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

struct Folder {
    _folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.set_client_name("test-harness");
        agent.call("claim_model", json!({ "path": "line.json", "goal": "extend the line", "doing": "adding Stations" })).unwrap();
        Folder { _folder: folder, user, agent }
    }
}

/// A line of `count` Stations, each with a process time that isn't a time.
fn many_stations(count: usize) -> String {
    let mut instances = vec![json!({ "name": "In", "class": "Source", "attributes": { "interval": "10" } })];
    let mut connections = Vec::new();
    for at in 1..=count {
        instances.push(json!({ "name": format!("Mill {at}"), "class": "Station", "attributes": { "process_time": "soon" } }));
        connections.push(json!({ "from": "In", "to": format!("Mill {at}"), "exit": at, "entrance": 1 }));
        connections.push(json!({ "from": format!("Mill {at}"), "to": "Out", "exit": 1, "entrance": at }));
    }
    instances.push(json!({ "name": "Out", "class": "Drain" }));
    json!({ "format_version": 3, "instances": instances, "connections": connections }).to_string()
}

fn about_mills(problems: &Value) -> Vec<&Value> {
    problems.as_array().unwrap().iter().filter(|problem| problem["message"].as_str().is_some_and(|message| message.contains("soon"))).collect()
}

#[test]
fn an_agent_gets_alike_problems_as_one_with_five_names_and_full_gives_every_one() {
    let folder = Folder::new("refusals-grouped");
    folder.agent.call("claim_model", json!({ "path": "many.json", "goal": "a wide line", "doing": "writing it" })).unwrap();
    let output = folder.agent.call("write_model", json!({ "path": "many.json", "text": many_stations(40) })).unwrap();
    let grouped = about_mills(&output["problems"]);
    assert_eq!(grouped.len(), 1, "{output:#}");
    assert_eq!(grouped[0]["count"], 40);
    assert_eq!(grouped[0]["names"], json!(["Mill 1", "Mill 2", "Mill 3", "Mill 4", "Mill 5"]));
    assert_eq!(grouped[0]["name"], "Mill 1");
    assert!(output["grouped"].as_str().unwrap().contains("full: true"));

    let full = folder.agent.call("write_model", json!({ "path": "many.json", "text": many_stations(40), "overwrite": true, "full": true })).unwrap();
    assert_eq!(about_mills(&full["problems"]).len(), 40);
    assert!(full.get("grouped").is_none());

    let user = folder.user.call("write_model", json!({ "path": "users.json", "text": many_stations(40) })).unwrap();
    assert_eq!(about_mills(&user["problems"]).len(), 40, "the user sees every one, as the window and the CLI show them");
    let validated = folder.agent.call("validate_model", json!({ "path": "many.json" })).unwrap();
    assert_eq!(about_mills(&validated["problems"]).len(), 40, "validate_model lists every one");
}

#[test]
fn an_agents_changes_are_saved_with_the_problems_they_leave_which_are_counted() {
    let folder = Folder::new("refusals-saved");
    let instances: Vec<Value> = (1..=12).map(|at| json!({ "name": format!("Mill {at}"), "class": "Station", "attributes": { "process_time": "soon" } })).collect();
    let saved = folder.agent.call("add_instances", json!({ "path": "line.json", "instances": instances })).unwrap();
    assert_eq!((saved["changed"].clone(), saved["valid"].clone(), saved["problems"].clone()), (json!(12), json!(false), json!(12)), "{saved:#}");
    let validated = folder.agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(about_mills(&validated["problems"]).len(), 12, "validate_model lists them");

    // The same problem about many instances, made by no change of a batch, comes as one.
    let written = folder.agent.call("write_model", json!({ "path": "line.json", "text": many_stations(8), "overwrite": true })).unwrap();
    assert_eq!(about_mills(&written["problems"])[0]["count"], 8);
}

#[test]
fn a_refused_batch_names_the_change_behind_each_problem() {
    let folder = Folder::new("refusals-change");
    folder.user.set_take_over(true);
    folder.user.set_no_new_problems(true);
    let error = folder
        .user
        .call_together(
            "line.json",
            vec![
                ("set_instance_values".to_string(), json!({ "path": "line.json", "values": [{ "name": "Press A", "attribute": "process_time", "value": "7" }] })),
                ("add_instances".to_string(), json!({ "path": "line.json", "instances": [{ "name": "Press B", "class": "Station" }] })),
                ("connect".to_string(), json!({ "path": "line.json", "connections": [{ "from": "Press B", "to": "Out" }] })),
                ("set_instance_values".to_string(), json!({ "path": "line.json", "values": [{ "name": "Press B", "attribute": "process_time", "value": "soon" }] })),
            ],
        )
        .unwrap_err();
    let json = error.to_json();
    let problem = about_mills(&json["problems"])[0];
    assert_eq!(problem["change"], "calls/3 values/0 (Press B.process_time)", "{json:#}");
    assert_eq!(problem["name"], "Press B");
    assert!(problem["pointer"].as_str().unwrap().starts_with("/instances/3"), "{problem}");
    assert!(error.to_string().contains("(calls/3 values/0 (Press B.process_time))"), "{error}");

    // The window's change operation names its item.
    folder.user.set_no_new_problems(true);
    let error = folder.user.call("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Press B", "class": "Station", "attributes": { "process_time": "soon" } }] })).unwrap_err();
    assert_eq!(about_mills(&error.to_json()["problems"])[0]["change"], "instances/0 (Press B)", "{error}");
}

#[test]
fn run_commands_names_the_command_behind_each_problem() {
    let folder = Folder::new("refusals-commands");
    folder.user.set_take_over(true);
    folder.user.set_no_new_problems(true);
    let error = folder.user.call("run_commands", json!({ "path": "line.json", "commands": "add Station as Press B; set Press B.process_time soon" })).unwrap_err();
    let json = error.to_json();
    let problem = about_mills(&json["problems"])[0];
    assert!(problem["change"].as_str().unwrap().starts_with("2nd command"), "{json:#}");
}

#[test]
fn a_batch_refused_for_touching_what_the_user_agreed_names_the_change_that_did() {
    let folder = Folder::new("refusals-agreed");
    folder.user.set_take_over(true);
    common::edit(&folder.user, json!({ "path": "line.json", "changes": [{ "change": "add_expectation", "id": "e1", "text": "Press A.working_share since start >= 10%" }] }))
        .unwrap();
    folder.user.set_take_over(false);
    folder.agent.call("get_status", json!({ "path": "line.json" })).unwrap();
    let error = folder.agent.call("remove_instances", json!({ "path": "line.json", "names": ["Out", "Press A"] })).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Agreed, "{error}");
    assert!(error.message.contains("By change: names/1 (Press A) changes the agreed expectation `e1`"), "{error}");
}
