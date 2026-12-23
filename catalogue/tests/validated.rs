//! The mark that a model passed `validate_model`, and quick runs (ADR 0041, spec issue 353, PR E5):
//! an agent saves a model with problems between its changes, so its runs and checks need a model
//! validate_model found valid since its last change, or a quick run. Every call here goes to the
//! catalogue itself, not through `common::call`, which validates before an agent's run.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Catalogue, ErrorKind, OperationError, Settings, Source};
use serde_json::{json, Value};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}],
  "expectations":[{"id":"e1","text":"Out.throughput_per_hour since start >= 100/h"}]}"#;

struct Place {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Place {
    fn new(name: &str) -> Place {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "trying it" })).unwrap();
        Place { folder, user, agent }
    }

    fn run(&self, catalogue: &Catalogue) -> Result<Value, OperationError> {
        catalogue.call("start_run", json!({ "model": "line.json", "length": "1h", "observations": 1, "wait": 30 }))
    }

    fn validate(&self) {
        let valid = self.agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
        assert_eq!(valid["valid"], true, "{valid}");
    }

    fn refused(&self, why: &str) {
        let refused = self.run(&self.agent).expect_err(why);
        assert_eq!(refused.kind, ErrorKind::NotValidated, "{why}: {refused}");
    }
}

#[test]
fn only_validate_model_with_a_path_marks_a_model_and_a_change_leaves_the_mark_behind() {
    let place = Place::new("validated-mark");
    let refused = place.run(&place.agent).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotValidated);
    assert!(refused.message.contains("validate_model") && refused.message.contains("quick"), "{refused}");
    // Listing, reading and validating the text mark nothing.
    place.agent.call("list_models", json!({ "with_problems": true })).unwrap();
    place.agent.call("get_status", json!({ "path": "line.json" })).unwrap();
    place.agent.call("validate_model", json!({ "text": LINE })).unwrap();
    place.refused("listed, read and its text validated");
    // The user's runs need none: the window and the CLI validate as they start.
    place.run(&place.user).unwrap();

    place.validate();
    let ran = place.run(&place.agent).unwrap();
    assert_fits_its_schema(&place.agent, "start_run", &ran);
    place.run(&place.agent).unwrap();

    // The agent's change, or anyone's, leaves the mark behind.
    place.agent.call("set_model_description", json!({ "path": "line.json", "description": "a line" })).unwrap();
    place.refused("changed by the agent");
    place.validate();
    place.user.set_take_over(true);
    place.user.call("run_commands", json!({ "path": "line.json", "commands": "set Work.process_time 6" })).unwrap();
    place.agent.call("read_model", json!({ "path": "line.json" })).unwrap();
    place.refused("changed by the user");
    // So does an undo, which writes the text back.
    place.validate();
    place.user.call("undo_model", json!({ "path": "line.json" })).unwrap();
    place.agent.call("read_model", json!({ "path": "line.json" })).unwrap();
    place.refused("undone");
}

#[test]
fn a_change_to_the_models_code_a_build_or_a_draft_leaves_the_mark_behind() {
    let place = Place::new("validated-code");
    place.validate();
    place.run(&place.agent).unwrap();
    // A source of its own code.
    place.folder.write("code/models/line/helper/src/lib.rs", "fn a() {}\n");
    place.refused("a source written");
    place.validate();
    place.run(&place.agent).unwrap();
    place.folder.write("code/models/line/helper/src/lib.rs", "fn b() {}\n");
    place.refused("a source changed");
    // A built module.
    place.validate();
    place.folder.write("code/models/line/helper.wasm", "built");
    place.refused("a module built");
    // What a build leaves in `target` isn't the model's.
    place.validate();
    place.folder.write("code/models/line/helper/target/debug/out", "anything");
    place.run(&place.agent).unwrap();
    // A library draft.
    place.folder.write("libraries/belts/drafts/line/library.json", r#"{"format_version":1,"name":"belts","version":1}"#);
    place.refused("a draft made");
}

#[test]
fn the_users_answer_carries_the_mark_over() {
    let place = Place::new("validated-answer");
    place.agent.call("add_request", json!({ "path": "line.json", "reason": "a faster line", "drafts": [{ "id": "e2", "text": "Out.throughput_per_hour since start >= 200/h", "scenarios": ["Without breakdowns"] }] })).unwrap();
    place.validate();
    place.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    place.run(&place.agent).unwrap();
    // The user's change to a draft too.
    place.agent.call("add_request", json!({ "path": "line.json", "reason": "still faster", "drafts": [{ "id": "e3", "text": "Out.throughput_per_hour since start >= 250/h", "scenarios": ["Without breakdowns"] }] })).unwrap();
    place.validate();
    place.user.call("set_draft", json!({ "path": "line.json", "request": "r2", "id": "e3", "draft": { "text": "Out.throughput_per_hour since start >= 240/h" } })).unwrap();
    place.run(&place.agent).unwrap();
}

#[test]
fn the_mark_lasts_from_one_cli_command_to_the_next() {
    let folder = TempFolder::new("validated-cli");
    Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    let as_agent = || {
        let mut settings = Settings::new(&folder.path, Source::CliAgent);
        settings.agent = Some("claude-code".to_string());
        Catalogue::open(settings).unwrap()
    };
    let start = json!({ "model": "line.json", "length": "1h", "observations": 1, "wait": 30 });
    assert_eq!(as_agent().call("start_run", start.clone()).unwrap_err().kind, ErrorKind::NotValidated);
    as_agent().call("validate_model", json!({ "path": "line.json" })).unwrap();
    as_agent().call("start_run", start).unwrap();
}

#[test]
fn a_check_needs_the_mark_but_one_current_is_given() {
    let place = Place::new("validated-check");
    let check = json!({ "path": "line.json", "names": ["Without breakdowns"], "wait": 30 });
    let refused = place.agent.call("run_scenarios", check.clone()).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotValidated, "{refused}");
    place.validate();
    let checked = place.agent.call("run_scenarios", check.clone()).unwrap();
    assert_fits_its_schema(&place.agent, "run_scenarios", &checked);
    // A request with a line for another scenario changes the file but leaves the check current, so it is
    // given as it is.
    place.agent.call("add_request", json!({ "path": "line.json", "reason": "a faster line", "drafts": [{ "id": "e2", "text": "Out.throughput_per_hour since start >= 200/h", "scenarios": ["With breakdowns"] }] })).unwrap();
    place.agent.call("run_scenarios", check).unwrap();
}

#[test]
fn a_quick_run_needs_no_mark_takes_one_observation_and_starts_no_check() {
    let place = Place::new("validated-quick");
    let quick = place.agent.call("start_run", json!({ "model": "line.json", "length": "1h", "quick": true, "wait": 30 })).unwrap();
    assert_fits_its_schema(&place.agent, "start_run", &quick);
    assert!(quick.get("checks").is_none_or(|runs| runs.as_array().is_some_and(Vec::is_empty)), "no check: {quick}");
    let run = quick["run"].as_str().unwrap();
    let status = place.agent.call("run_status", json!({ "run": run })).unwrap();
    assert_eq!((&status["quick"], &status["observations"]), (&json!(true), &json!(1)), "{status}");
    let results = place.agent.call("run_results", json!({ "run": run })).unwrap();
    assert_eq!(results["quick"], true);
    // Its variants are quick too.
    let with_variant = place
        .agent
        .call("start_run", json!({ "model": "line.json", "length": "1h", "quick": true, "variants": [{ "label": "slower", "commands": "set Work.process_time 8" }], "wait": 30 }))
        .unwrap();
    let variant = with_variant["variants"][0]["run"].as_str().unwrap();
    assert_eq!(place.agent.call("run_status", json!({ "run": variant })).unwrap()["quick"], true);
    // A run that isn't quick says nothing of it.
    place.validate();
    let full = place.run(&place.agent).unwrap();
    let status = place.agent.call("run_status", json!({ "run": full["run"] })).unwrap();
    assert!(status.get("quick").is_none(), "{status}");
    // No quick run counts as a scenario's check.
    let checks = place.user.call("query_results", json!({ "sql": "SELECT count(*) FROM runs WHERE quick = 1 AND check_number IS NOT NULL" })).unwrap();
    assert_eq!(checks["rows"][0][0], 0);
    let quick_runs = place.user.call("query_results", json!({ "sql": "SELECT count(*) FROM runs WHERE quick = 1" })).unwrap();
    assert_eq!(quick_runs["rows"][0][0], 3);

    // A model with problems is still refused, listing them.
    place.agent.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "process_time", "value": "soon" }] })).unwrap();
    let refused = place.agent.call("start_run", json!({ "model": "line.json", "length": "1h", "quick": true })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::InvalidModel, "{refused}");
    assert!(!refused.problems.is_empty());
}

#[test]
fn a_model_with_problems_is_never_marked_and_its_next_step_is_to_fix_them() {
    let place = Place::new("validated-problems");
    place.agent.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "process_time", "value": "soon" }] })).unwrap();
    let valid = place.agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(valid["valid"], false);
    assert_eq!(place.run(&place.agent).unwrap_err().kind, ErrorKind::InvalidModel, "the problems first");
    let status = place.agent.call("get_status", json!({ "path": "line.json" })).unwrap();
    assert_eq!(status["next_step"]["kind"], "fix_problems", "{status}");
    place.agent.call("set_instance_values", json!({ "path": "line.json", "values": [{ "name": "Work", "attribute": "process_time", "value": "5" }] })).unwrap();
    let status = place.agent.call("get_status", json!({ "path": "line.json" })).unwrap();
    assert_eq!(status["next_step"]["kind"], "validate", "{status}");
    place.refused("mended but not validated");
}

#[test]
fn a_variant_takes_commands_only() {
    let place = Place::new("validated-variants");
    place.validate();
    let refused = place
        .agent
        .call("start_run", json!({ "model": "line.json", "length": "1h", "variants": [{ "label": "slower", "changes": [{ "change": "set_attribute", "target": { "instance": "Work" }, "attribute": "process_time", "value": "8" }] }] }))
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::InvalidInput);
    assert!(refused.message.contains("`commands`"), "{refused}");
    let schema = place.agent.operations().find(|operation| operation.name == "start_run").unwrap().agent_input_schema.to_string();
    assert!(!schema.contains("\"changes\""), "variants' `changes` aren't offered: {schema}");
}

#[test]
fn the_windows_validate_marks_nothing() {
    let place = Place::new("validated-window");
    let window = Catalogue::open(Settings::new(&place.folder.path, Source::Ui)).unwrap();
    let valid = window.call("validate_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(valid["valid"], true);
    place.refused("validated only in the window");
    drop(window);
    // The CLI user's validate marks it, as an agent's does.
    place.user.call("validate_model", json!({ "path": "line.json" })).unwrap();
    place.run(&place.agent).unwrap();
}
