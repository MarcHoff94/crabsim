//! Scenarios (ADR 0043), through `call(name, JSON)`: checks of a model in the conditions the user
//! defined, a verdict in each, one scenario's change leaving the others current, the scenarios
//! that run by themselves at their milestones and not after every change, experiments in a
//! scenario, how an agent may only propose one, and get_status's requests and next step.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

const WITHOUT: &str = "Without breakdowns";
const WITH: &str = "With breakdowns";

/// Source every 10 s, Press A 8 s, so it works 80% of the time, then a Drain, with the two
/// scenarios of a new model. A line naming no scenario counts without breakdowns.
fn line(expectations: Value) -> String {
    let mut expectations = expectations;
    for line in expectations.as_array_mut().unwrap() {
        if line.get("scenarios").is_none() {
            line["scenarios"] = json!([WITHOUT]);
        }
    }
    json!({
        "format_version": 4,
        "classes": [{ "name": "Press", "parent": "Station" }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Press A", "class": "Press", "attributes": { "process_time": "8" } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press A", "exit": 1, "entrance": 1 },
            { "from": "Press A", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": expectations
    })
    .to_string()
}

struct Folder {
    folder: TempFolder,
    user: Catalogue,
}

impl Folder {
    fn new(name: &str, expectations: Value) -> Folder {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": line(expectations) })).unwrap();
        Folder { folder, user }
    }

    fn agent(&self) -> Catalogue {
        let agent = Catalogue::open(Settings::new(&self.folder.path, Source::Mcp)).unwrap();
        agent.set_client_name("test-harness");
        agent
    }

    fn status(&self, catalogue: &Catalogue) -> Value {
        let status = catalogue.call("get_status", json!({ "path": "line.json", "full": true })).unwrap();
        common::assert_fits_its_schema(catalogue, "get_status", &status);
        status
    }

    /// Checks the scenarios `names` and waits for them.
    fn check(&self, names: &[&str]) -> Value {
        let checked = self.user.call("run_scenarios", json!({ "path": "line.json", "names": names, "wait": 60, "full": true })).unwrap();
        common::assert_fits_its_schema(&self.user, "run_scenarios", &checked);
        checked
    }

    /// Makes a change operation on the file as the user, who may make every one.
    fn user(&self, name: &str, mut input: Value) -> Value {
        input["path"] = json!("line.json");
        let output = self.user.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input}: {error}"));
        common::assert_fits_its_schema(&self.user, name, &output);
        output
    }

    /// Gives Press A failures, 90% available.
    fn let_it_fail(&self) {
        self.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "failures", "value": { "availability": 0.9, "repair_time": { "erlang": { "mean": "0:05:00", "k": 2 } } } }]));
    }

    fn edit(&self, changes: Value) {
        common::edit(&self.user, json!({ "path": "line.json", "changes": changes })).unwrap();
    }

    fn runs(&self) -> usize {
        let rows = self.user.call("query_results", json!({ "sql": "SELECT count(*) FROM runs" })).unwrap();
        rows["rows"][0][0].as_u64().unwrap() as usize
    }

    /// Waits until no run of `catalogue` is going.
    fn settle(&self, catalogue: &Catalogue) {
        catalogue.wait_for_runs();
    }
}

fn expectation<'s>(status: &'s Value, id: &str) -> &'s Value {
    status["expectations"].as_array().unwrap().iter().find(|expectation| expectation["id"] == id).unwrap_or_else(|| panic!("no {id} in {status:#}"))
}

fn scenario<'s>(status: &'s Value, name: &str) -> &'s Value {
    status["scenarios"].as_array().unwrap().iter().find(|scenario| scenario["name"] == name).unwrap_or_else(|| panic!("no {name} in {status:#}"))
}

/// The verdict of the line `id` in the scenario `name`.
fn verdict_in(status: &Value, id: &str, name: &str) -> Value {
    expectation(status, id)["scenarios"].as_array().unwrap().iter().find(|inside| inside["scenario"] == name).unwrap_or_else(|| panic!("{id} doesn't count in {name}"))["verdict"].clone()
}

#[test]
fn a_scenario_is_met_until_a_check_finds_a_change_broke_it() {
    let folder = Folder::new("scenarios-check", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let status = folder.status(&folder.user);
    assert_eq!(status["summary"], "0 of 1 scenario met", "nothing agreed counts with breakdowns: {status:#}");
    assert_eq!(scenario(&status, WITHOUT)["summary"], "never run");
    let checked = folder.check(&[WITHOUT]);
    assert_eq!(checked["started"], json!([WITHOUT]));
    assert_eq!(checked["status"]["summary"], "1 of 1 scenario met", "{checked:#}");
    let run = checked["runs"][0]["run"].as_str().unwrap();
    let it = scenario(&checked["status"], WITHOUT);
    assert_eq!((it["verdict"].clone(), it["current"].clone(), it["run"].clone(), it["summary"].clone()), (json!("met"), json!(true), json!(run), json!(format!("met by {run}"))));
    assert_eq!(it["settings"], json!({ "length": "1d 00:00:00", "warm_up": "00:00:00", "observations": 1 }), "{it:#}");
    let busy = expectation(&checked["status"], "busy");
    assert_eq!((busy["verdict"].clone(), busy["scenarios"][0]["found"].clone()), (json!("met"), json!("79.99%")), "the share of the day after the first MU's arrival");
    // Checking again as it is gives the same check.
    let again = folder.check(&[WITHOUT]);
    assert_eq!((again["started"].clone(), again["runs"].clone()), (json!([]), checked["runs"].clone()));

    // A change isn't checked by itself, so the verdict stays, not checked since that change.
    let before = folder.runs();
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "5" }]));
    assert_eq!(folder.runs(), before, "no check after a change");
    let status = folder.status(&folder.user);
    let it = scenario(&status, WITHOUT);
    assert_eq!((it["verdict"].clone(), it["current"].clone()), (json!("met"), json!(false)));
    let change = it["not_checked_since"].as_i64().expect("a change since");
    assert!(it["summary"].as_str().unwrap().ends_with(&format!("not checked since change {change}")), "{status:#}");
    assert_eq!(expectation(&status, "busy")["current"], false);
    // At 5 s a Press fed every 10 s works at most half the time, which crabsim says before a
    // check finds it.
    assert!(status["next"].as_str().unwrap().starts_with("crabsim works out that busy can't be met as the model is"), "{status:#}");
    // Checked, it isn't met.
    let checked = folder.check(&[WITHOUT]);
    assert_eq!(checked["status"]["summary"], "0 of 1 scenario met");
    assert_eq!(expectation(&checked["status"], "busy")["verdict"], "not_met");
    assert!(checked["status"]["next"].as_str().unwrap().contains("busy"), "{checked:#}");
    // Undone, the latest check is of the 5 s version.
    folder.user.call("undo_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(scenario(&folder.status(&folder.user), WITHOUT)["current"], false);
    assert_eq!(folder.check(&[WITHOUT])["status"]["summary"], "1 of 1 scenario met");
}

#[test]
fn a_line_is_met_in_one_scenario_and_not_in_another_and_the_worst_line_makes_a_scenarios_verdict() {
    let folder = Folder::new(
        "scenarios-both",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 79%", "scenarios": [WITHOUT, WITH] },
            { "id": "some", "text": "Out.mus_in since start >= 100", "scenarios": [WITH] }
        ]),
    );
    folder.let_it_fail();
    folder.user("set_scenario", json!({ "name": WITH, "length": "5d", "observations": 5 }));
    let checked = folder.check(&[]);
    let status = &checked["status"];
    assert_eq!(checked["runs"].as_array().unwrap().len(), 2, "every scenario, a run each: {checked:#}");
    assert_eq!((verdict_in(status, "busy", WITHOUT), verdict_in(status, "busy", WITH), verdict_in(status, "some", WITH)), (json!("met"), json!("not_met"), json!("met")), "{status:#}");
    assert_eq!((scenario(status, WITHOUT)["verdict"].clone(), scenario(status, WITH)["verdict"].clone()), (json!("met"), json!("not_met")));
    assert_eq!(expectation(status, "busy")["verdict"], "not_met", "the worst of its scenarios'");
    assert_eq!(status["summary"], "1 of 2 scenarios met");
    assert_eq!(status["next_step"], json!({ "kind": "change_model", "whose": "anyone", "scenarios": [WITH], "lines": ["busy"] }));
    // The store keeps which scenario each check ran, as it was, and judges only its lines.
    let run = checked["runs"][1]["run"].as_str().unwrap();
    let results = folder.user.call("run_results", json!({ "run": run })).unwrap();
    common::assert_fits_its_schema(&folder.user, "run_results", &results);
    assert_eq!((results["scenario"].clone(), results["scenario_as_run"].clone()), (json!(WITH), json!({ "name": WITH, "length": "5d 00:00:00", "observations": 5 })), "{results:#}");
    let first = folder.user.call("run_results", json!({ "run": checked["runs"][0]["run"] })).unwrap();
    assert_eq!(first["expectations"].as_array().unwrap().len(), 1, "{first:#}");
    assert_eq!(first["observations"], 1, "nothing is random without breakdowns");
}

/// The seat line's example: what verification and validation gave before is what the two scenarios
/// a file's stages become give, seed for seed.
#[test]
fn a_files_stages_become_scenarios_that_give_the_same_figures() {
    let mut old: Value = serde_json::from_str(&line(json!([]))).unwrap();
    old["format_version"] = json!(3);
    old.as_object_mut().unwrap().remove("scenarios");
    old["instances"][1]["attributes"]["failures"] = json!({ "availability": 0.9, "repair_time": { "erlang": { "mean": "0:05:00", "k": 2 } } });
    old["expectations"] = json!([
        { "id": "busy", "text": "Press A.working_share since start >= 70%" },
        { "id": "rate", "text": "Out.mus_in since start = 8000 ± 10%", "stage": "validation", "source": "the MES" }
    ]);
    old["stages"] = json!({ "verification": { "length": "2d" }, "validation": { "length": "3d", "warm_up": "1d", "observations": 4 } });
    let folder = TempFolder::new("scenarios-from-stages");
    folder.write("line.json", &old.to_string());
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    // As verification and validation ran: the model as it is, deterministic and not.
    let run = |input: Value| {
        let run = user.call("start_run", input).unwrap()["run"].as_str().unwrap().to_string();
        user.wait_for_runs();
        run
    };
    let verification = run(json!({ "model": "line.json", "length": "2d", "deterministic": true }));
    let validation = run(json!({ "model": "line.json", "length": "3d", "warm_up": "1d", "observations": 4 }));
    let checked = user.call("run_scenarios", json!({ "path": "line.json", "wait": 60 })).unwrap();
    let names: Vec<&str> = checked["runs"].as_array().unwrap().iter().map(|run| run["scenario"].as_str().unwrap()).collect();
    assert_eq!(names, [WITHOUT, WITH], "{checked:#}");
    let figures = |run: &str| user.call("query_results", json!({ "sql": format!("SELECT observation, object, statistic, value FROM statistics WHERE run = '{run}' ORDER BY 1, 2, 3") })).unwrap()["rows"].clone();
    for (before, now) in [(&verification, 0), (&validation, 1)] {
        let (before, now) = (figures(before), figures(checked["runs"][now]["run"].as_str().unwrap()));
        assert!(before.as_array().unwrap().len() > 20);
        assert_eq!(before, now);
    }
}

#[test]
fn a_change_to_one_scenario_leaves_the_others_current() {
    let folder = Folder::new(
        "scenarios-current",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": [WITHOUT, "Slow"] },
            { "id": "out", "text": "Out.mus_in since start >= 100", "scenarios": ["Slow"] }
        ]),
    );
    let folder = {
        // `line` wrote it with an unknown scenario, which is a problem until it is there.
        let status = folder.status(&folder.user);
        assert_eq!(status["next_step"]["kind"], "fix_problems", "{status:#}");
        folder
    };
    folder.user("add_scenario", json!({ "name": "Slow", "length": "2d", "changes": [{ "classes": ["Press"], "attribute": "process_time", "value": "+20%" }] }));
    let checked = folder.check(&[]);
    let current = |status: &Value| [WITHOUT, WITH, "Slow"].map(|name| scenario(status, name)["current"] == true);
    assert_eq!(current(&checked["status"]), [true, true, true], "{checked:#}");
    assert_eq!(scenario(&checked["status"], "Slow")["settings"]["length"], "2d 00:00:00");
    // The scenario's own value holds in it: 9.6 s of every 10.
    let slow = expectation(&checked["status"], "busy")["scenarios"][1]["found"].as_str().unwrap().to_string();
    assert!(slow.starts_with("95.9"), "{slow}");
    // The model in the file is as it was.
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(file["instances"][1]["attributes"]["process_time"], "00:00:08", "{file:#}");

    // One scenario's settings or values leave the others current.
    folder.user("set_scenario", json!({ "name": "Slow", "length": "3d" }));
    assert_eq!(current(&folder.status(&folder.user)), [true, true, false]);
    let again = folder.check(&[]);
    assert_eq!(again["started"], json!(["Slow"]), "only what isn't current runs: {again:#}");
    // So does what one line says: only its scenarios are judged anew.
    folder.user("set_expectation", json!({ "id": "out", "text": "Out.mus_in since start >= 200" }));
    assert_eq!(current(&folder.status(&folder.user)), [true, true, false]);
    folder.check(&[]);
    // The model changed changes them all.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "In" }, "attribute": "interval", "value": "11" }]));
    assert_eq!(current(&folder.status(&folder.user)), [false, false, false]);
}

#[test]
fn a_scenario_that_no_longer_fits_the_model_cant_run_and_the_model_and_the_others_can() {
    let folder = Folder::new("scenarios-problems", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": [WITHOUT, WITH] }]));
    // A scenario that names what isn't there is refused at the change that writes it.
    let refused = folder.user.call("set_scenario", json!({ "path": "line.json", "name": WITH, "changes": [{ "objects": ["Press Z"], "attribute": "process_time", "value": "9s" }] }));
    let changed = match refused {
        Ok(changed) => changed,
        Err(error) => panic!("saved with its problem, as a change to a model is: {error}"),
    };
    assert_eq!(changed["scenario_problems"][0]["pointer"], "/scenarios/1/changes/0/objects/0", "{changed:#}");
    let validated = folder.user.call("validate_model", json!({ "path": "line.json" })).unwrap();
    common::assert_fits_its_schema(&folder.user, "validate_model", &validated);
    assert_eq!((validated["valid"].clone(), validated["scenario_problems"][0]["pointer"].clone()), (json!(true), json!("/scenarios/1/changes/0/objects/0")), "{validated:#}");
    let status = folder.status(&folder.user);
    assert_eq!(scenario(&status, WITH)["summary"], "can't run");
    assert_eq!(status["next_step"], json!({ "kind": "fix_scenario", "whose": "anyone", "scenarios": [WITH] }), "{status:#}");
    // Running it, or all, is refused and starts none; the other runs.
    let before = folder.runs();
    for names in [json!([WITH]), json!([])] {
        let error = folder.user.call("run_scenarios", json!({ "path": "line.json", "names": names })).unwrap_err();
        assert!(error.message.contains(WITH), "{error}");
    }
    assert_eq!(folder.runs(), before);
    assert_eq!(verdict_in(&folder.check(&[WITHOUT])["status"], "busy", WITHOUT), "met");
    let error = folder.user.call("run_scenarios", json!({ "path": "line.json", "names": ["Nothing"] })).unwrap_err();
    assert!(error.message.contains(WITHOUT) && error.message.contains(WITH), "names those there are: {error}");
}

#[test]
fn only_what_is_agreed_makes_a_scenarios_verdict_and_its_check_stays_current_once_accepted() {
    let folder = Folder::new("scenarios-drafts", json!([]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a busy press", "doing": "agreeing" })).unwrap();
    let propose = |words: &str, id: &str, text: &str| {
        common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": words, "drafts": [{ "id": id, "text": text }] }] })).unwrap();
    };
    propose("keep the press busy", "busy", "Press A.working_share since start >= 70%");
    let summary = |checked: &Value| scenario(&checked["status"], WITHOUT)["summary"].as_str().unwrap().to_string();
    let run = |checked: &Value| checked["runs"][0]["run"].as_str().unwrap().to_string();
    let checked = folder.check(&[WITHOUT]);
    assert_eq!(checked["status"]["requests"][0]["drafts"][0]["verdict"], "met", "a draft is judged: {checked:#}");
    assert_eq!(checked["status"]["summary"], "nothing agreed yet", "but no scenario's verdict rests on it");
    assert!(scenario(&checked["status"], WITHOUT).get("verdict").is_none());
    assert_eq!(summary(&checked), format!("drafts met by {}; nothing agreed counts in it yet", run(&checked)));
    assert!(checked["status"]["next"].as_str().unwrap().starts_with("answer r1"), "{checked:#}");
    propose("ship a lot", "lots", "Out.mus_in since start >= 10000");
    let checked = folder.check(&[WITHOUT]);
    assert_eq!(summary(&checked), format!("drafts not all met by {}; nothing agreed counts in it yet", run(&checked)));
    // Accepted, the check that judged it as a draft counts at once, by the agreed lines alone.
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let status = folder.status(&folder.user);
    assert_eq!(scenario(&status, WITHOUT)["summary"], format!("met by {}", run(&checked)), "{status:#}");
    assert_eq!((status["summary"].clone(), scenario(&status, WITHOUT)["current"].clone()), (json!("1 of 1 scenario met"), json!(true)));
}

#[test]
fn a_request_brings_a_scenario_with_the_lines_that_count_in_it_accepted_in_one_step() {
    let folder = Folder::new("scenarios-request", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a bad month", "doing": "agreeing" })).unwrap();
    let request = json!({
        "path": "line.json", "words": "it should still ship in a bad month",
        "scenarios": [
            { "name": "A bad month", "length": "2d", "changes": [{ "classes": ["Press"], "attribute": "process_time", "value": "+20%" }] },
            { "replaces": WITH, "observations": 20 }
        ],
        "drafts": [{ "id": "out", "text": "Out.mus_in since start >= 16000", "scenarios": ["A bad month"] }]
    });
    let added = agent.call("add_request", request).unwrap();
    common::assert_fits_its_schema(&agent, "add_request", &added);
    // It waits: the model's scenarios are as they were, and what it proposes is shown.
    let status = folder.status(&folder.user);
    assert_eq!(status["scenarios"].as_array().unwrap().len(), 2, "{status:#}");
    let r1 = &status["requests"][0];
    assert_eq!(r1["scenarios"][0], json!({ "scenario": { "name": "A bad month", "length": "2d 00:00:00", "changes": [{ "classes": ["Press"], "attribute": "process_time", "value": "+20%" }] } }), "{r1:#}");
    assert_eq!(r1["scenarios"][1], json!({ "scenario": { "name": WITH, "observations": 20 }, "replaces": WITH }), "{r1:#}");
    assert_eq!(r1["drafts"][0]["scenarios"][0]["proposed"], true, "judged once accepted: {r1:#}");
    // Asked for a longer one, the agent revises it, and the thread says how.
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "ask_for_changes", "comment": "a whole month" })).unwrap();
    agent.call("set_draft", json!({ "path": "line.json", "request": "r1", "id": "A bad month", "scenario": { "length": "30d" } })).unwrap();
    let status = folder.status(&folder.user);
    let thread = status["requests"][0]["thread"].as_array().unwrap();
    let note = thread.last().unwrap()["comment"].as_str().unwrap();
    assert!(note.contains("the scenario `A bad month`'s length from 2d") && note.contains("to 30d"), "{note}");
    let accepted = folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    common::assert_fits_its_schema(&folder.user, "answer_request", &accepted);
    assert_eq!((accepted["agreed"].clone(), accepted["scenarios"].clone()), (json!(["out"]), json!([WITH, "A bad month"])), "{accepted:#}");
    let checked = folder.check(&["A bad month"]);
    assert_eq!(verdict_in(&checked["status"], "out", "A bad month"), "met", "{checked:#}");
    let with = scenario(&checked["status"], WITH);
    assert_eq!(with["settings"]["observations"], 20, "{with:#}");
    // Undone, the scenario and its line go together.
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.user.call("undo_model", json!({ "path": "line.json" })).unwrap();
    let status = folder.status(&folder.user);
    assert_eq!((status["scenarios"].as_array().unwrap().len(), status["expectations"].as_array().unwrap().len()), (2, 1), "{status:#}");
}

#[test]
fn an_agent_is_refused_every_way_to_a_changed_scenario_and_shown_the_request() {
    let folder = Folder::new("scenarios-guard", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "pass", "doing": "trying" })).unwrap();
    let before = folder.folder.read("line.json");
    let refused = |name: &str, input: Value| {
        let mut input = input;
        input["path"] = json!("line.json");
        let error = agent.call(name, input).unwrap_err();
        assert!(error.message.contains("add_request"), "{name}: {error}");
        assert_eq!(folder.folder.read("line.json"), before, "{name}");
        error.message
    };
    // The scenario operations are the user's, and the refusal shows the request instead.
    let shown = refused("set_scenario", json!({ "name": WITHOUT, "length": "1:00:00" }));
    let (_, call) = shown.split_once("add_request ").unwrap();
    let call: Value = serde_json::Deserializer::from_str(call).into_iter().next().unwrap().unwrap();
    assert_eq!(call["scenarios"], json!([{ "replaces": WITHOUT, "length": "1:00:00" }]), "{shown}");
    refused("add_scenario", json!({ "name": "Easy", "length": "1:00:00" }));
    refused("remove_scenario", json!({ "name": WITH }));
    // Writing the file whole with a scenario changed, added or left out.
    let file: Value = serde_json::from_str(&before).unwrap();
    let whole = |change: &dyn Fn(&mut Value)| {
        let mut file = file.clone();
        change(&mut file);
        json!({ "text": file.to_string(), "overwrite": true })
    };
    let said = refused("write_model", whole(&|file| file["scenarios"][0]["length"] = json!("1:00:00")));
    assert!(said.contains(&format!("changes the scenario `{WITHOUT}`")), "{said}");
    let said = refused("write_model", whole(&|file| file["scenarios"].as_array_mut().unwrap().push(json!({ "name": "Easy" }))));
    assert!(said.contains("adds the scenario `Easy`"), "{said}");
    let said = refused("write_model", whole(&|file| drop(file["scenarios"].as_array_mut().unwrap().remove(1))));
    assert!(said.contains(&format!("removes the scenario `{WITH}`")), "{said}");
    // Left out with everything agreed, the file keeps its own.
    let mut bare = file.clone();
    for part in ["expectations", "requests", "scenarios"] {
        bare.as_object_mut().unwrap().remove(part);
    }
    agent.call("write_model", json!({ "path": "line.json", "text": bare.to_string(), "overwrite": true })).unwrap();
    assert_eq!(folder.folder.read("line.json"), before);
    // An agent whose profile gives it an operation of the user's may use that one, as with
    // expectations.
    agent.give_operations(&["set_scenario".to_string()]);
    agent.call("set_scenario", json!({ "path": "line.json", "name": WITHOUT, "length": "1:00:00" })).unwrap();
    // Renaming an object a scenario names is the agent's to do: the row says the same.
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.user("set_scenario", json!({ "name": WITH, "changes": [{ "objects": ["Press A"], "attribute": "process_time", "value": "9s" }, { "all": true, "attribute": "detour", "value": "Press A" }, { "all": true, "attribute": "detour", "value": "Press" }] }));
    agent.call("claim_model", json!({ "path": "line.json", "goal": "tidy", "doing": "renaming" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "rename_instance", "name": "Press A", "to": "Press 1" }, { "change": "rename_class", "name": "Press", "to": "Former" }] })).unwrap();
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(file["scenarios"][1]["changes"][0]["objects"], json!(["Press 1"]));
    // So does a value naming another object, or a class.
    assert_eq!((&file["scenarios"][1]["changes"][1]["value"], &file["scenarios"][1]["changes"][2]["value"]), (&json!("Press 1"), &json!("Former")));
    let mut other = file.clone();
    other["scenarios"][1]["changes"][1]["value"] = json!("Press B");
    let refused = |file: &Value| {
        let said = agent.call("write_model", json!({ "path": "line.json", "text": file.to_string(), "overwrite": true })).unwrap_err().message;
        assert!(said.contains(&format!("changes the scenario `{WITH}`")), "{said}");
    };
    refused(&other);
    // Nor can it put any object in the class's place in the very change that renames the class.
    for object in file["instances"].as_array().unwrap() {
        let mut swapped: Value = serde_json::from_str(&file.to_string().replace("Former", "Latter")).unwrap();
        swapped["scenarios"][1]["changes"][2]["value"] = object["name"].clone();
        refused(&swapped);
    }
}

/// The run keeps the scenario's model, in which nothing has the text the line compares with.
#[test]
fn a_check_reads_back_a_line_on_a_text_its_scenario_took_away() {
    let folder = Folder::new("scenarios-text", json!([]));
    let mut file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    file["classes"][0]["attributes"] = json!({ "own_attributes": { "finish": { "type": "String", "default": "red" } } });
    file["scenarios"] = json!([{ "name": "Blue", "length": "1:00:00", "observations": 1, "changes": [{ "classes": ["Press"], "attribute": "finish", "value": "blue" }] }]);
    file["expectations"] = json!([
        { "id": "red", "text": "Press A.finish now = red", "scenarios": ["Blue"] },
        { "id": "blue", "text": "Press A.finish now = blue", "scenarios": ["Blue"] }
    ]);
    folder.user("write_model", json!({ "text": file.to_string(), "overwrite": true }));
    let checked = folder.check(&["Blue"]);
    let status = &checked["status"];
    assert_eq!(scenario(status, "Blue")["current"], true, "{checked:#}");
    assert_eq!((verdict_in(status, "red", "Blue"), verdict_in(status, "blue", "Blue")), (json!("not_met"), json!("met")), "{checked:#}");
    let run = checked["runs"][0]["run"].as_str().unwrap();
    folder.user.call("get_decisions", json!({ "run": run, "object": "Press A" })).unwrap();
    // The model file itself has none of it, and what a run doesn't read leaves the check current.
    assert!(!folder.folder.read("line.json").contains("texts_replaced"));
}

#[test]
fn a_scenario_gives_a_source_another_mu_class_and_an_attribute_of_the_users_own_another_value() {
    let folder = Folder::new("scenarios-own", json!([{ "id": "all", "text": "Out.mus_in since start >= 100", "scenarios": [WITHOUT, WITH] }]));
    folder.user("set_enums", json!({ "enums": [{ "name": "Paint", "words": ["red", "blue"] }] }));
    folder.edit(json!([
        { "change": "add_class", "name": "Door", "parent": "MU" },
        { "change": "add_class", "name": "Frame", "parent": "MU" },
        { "change": "set_attribute", "target": { "class": "Press" }, "attribute": "own_attributes", "value": { "tool_wear": { "type": "Share", "default": "0%" }, "spare": { "type": "Object", "default": "" }, "paint": { "type": "Paint", "default": "red" } } },
        { "change": "set_attribute", "target": { "instance": "In" }, "attribute": "mu_class", "value": "Door" },
    ]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "worn tools", "doing": "proposing" })).unwrap();
    // An agent proposes it as any other row, in the types the classes declare.
    let propose = |attribute: &str, value: Value| agent.call("add_request", json!({ "path": "line.json", "reason": "tools wear", "scenarios": [{ "name": "Worn", "changes": [{ "classes": ["Press"], "attribute": attribute, "value": value }] }] }));
    propose("tool_wear", json!("60%")).unwrap();
    propose("tool_wear", json!("soon")).unwrap_err();
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    // A name nothing declares is the scenario's problem, and the model's others stay as they are.
    folder.user("set_scenario", json!({ "name": WITH, "changes": [{ "classes": ["Press"], "attribute": "tool_waer", "value": "60%" }] }));
    let status = folder.status(&folder.user);
    assert!(scenario(&status, WITH).to_string().contains("tool_wear"), "it says what was likely meant: {status:#}");
    folder.settle(&agent);
    let status = folder.status(&folder.user);
    assert_eq!(scenario(&status, WITHOUT)["verdict"], "met", "{status:#}");

    folder.user("set_scenario", json!({ "name": WITH, "observations": 1, "changes": [
        { "objects": ["In"], "attribute": "mu_class", "value": "Frame" },
        { "classes": ["Press"], "attribute": "tool_wear", "value": "60%" },
        { "classes": ["Press"], "attribute": "spare", "value": "Out" },
        { "classes": ["Press"], "attribute": "paint", "value": "blue" },
    ] }));
    let checked = folder.check(&[WITH]);
    assert_eq!(scenario(&checked["status"], WITH)["verdict"], "met", "{checked:#}");
    let run = checked["runs"][0]["run"].as_str().unwrap();
    let made = folder.user.call("run_results", json!({ "run": run })).unwrap().to_string();
    assert!(made.contains("Frame"), "the scenario's MUs are Frames: {made}");

    // What its values name follows a rename an agent makes, which changes nothing agreed.
    agent.call("claim_model", json!({ "path": "line.json", "goal": "tidy", "doing": "renaming" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [
        { "change": "rename_class", "name": "Frame", "to": "Window frame" },
        { "change": "rename_instance", "name": "Out", "to": "Exit" },
    ] })).unwrap();
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    let values = |file: &Value| file["scenarios"][1]["changes"].as_array().unwrap().iter().map(|row| row["value"].clone()).collect::<Vec<Value>>();
    assert_eq!(values(&file), [json!("Window frame"), json!("60%"), json!("Exit"), json!("blue")]);
    // An enum's word is a value like any other, as in an agreed line: the user renames it.
    let said = agent.call("rename_enum", json!({ "path": "line.json", "name": "Paint", "word": "blue", "to": "navy" })).unwrap_err().message;
    assert!(said.contains(&format!("changes the scenario `{WITH}`")), "{said}");
    // Another MU class, object or word instead is a change of the scenario.
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    for (row, value) in [(0, "Door"), (1, "50%"), (2, "Press A"), (3, "red")] {
        let mut other = file.clone();
        other["scenarios"][1]["changes"][row]["value"] = json!(value);
        let said = agent.call("write_model", json!({ "path": "line.json", "text": other.to_string(), "overwrite": true })).unwrap_err().message;
        assert!(said.contains(&format!("changes the scenario `{WITH}`")), "{value}: {said}");
    }
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.user("rename_enum", json!({ "name": "Paint", "word": "blue", "to": "navy" }));
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(values(&file)[3], "navy");
}

#[test]
fn a_new_model_starts_with_two_scenarios_and_one_cant_go_while_a_line_counts_in_it_alone() {
    let folder = Folder::new("scenarios-new", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(file["scenarios"], json!([{ "name": WITHOUT, "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] }, { "name": WITH }]));
    // An agent's new model has them too, without being refused for them.
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "new.json", "goal": "a new line", "doing": "starting" })).unwrap();
    agent.call("write_model", json!({ "path": "new.json", "text": "{\"format_version\": 4, \"instances\": [{\"name\": \"In\", \"class\": \"Nothing\"}]}" })).unwrap();
    let new: Value = serde_json::from_str(&folder.folder.read("new.json")).unwrap();
    assert_eq!(new["scenarios"], file["scenarios"], "with its problems too: {new:#}");

    let refused = folder.user.call("remove_scenario", json!({ "path": "line.json", "name": WITHOUT })).unwrap_err();
    assert!(refused.message.contains("busy"), "names the line: {refused}");
    folder.user("set_scenario", json!({ "name": WITHOUT, "to": "Smooth" }));
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(file["expectations"][0]["scenarios"], json!(["Smooth"]), "renamed where it counts: {file:#}");
    folder.user("set_expectation", json!({ "id": "busy", "scenarios": ["Smooth", WITH] }));
    folder.user("remove_scenario", json!({ "name": "Smooth" }));
    let file: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    assert_eq!(file["expectations"][0]["scenarios"], json!([WITH]));
    // A line without a scenario is refused, naming those there are.
    let refused = folder.user.call("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "Out.mus_in since start >= 1" }] })).unwrap_err();
    assert!(refused.message.contains(WITH), "{refused}");
}

#[test]
fn an_experiment_in_a_scenario_is_judged_by_its_lines_and_one_without_judges_nothing() {
    let folder = Folder::new(
        "scenarios-experiment",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%" },
            { "id": "slow", "text": "Press A.working_share since start >= 90%", "scenarios": ["Slow"] }
        ]),
    );
    folder.user("add_scenario", json!({ "name": "Slow", "length": "4:00:00", "warm_up": "1:00:00", "observations": 2, "changes": [{ "objects": ["Press A"], "attribute": "process_time", "value": "+20%" }] }));
    let run = |input: Value| {
        let mut input = input;
        input["model"] = json!("line.json");
        let started = folder.user.call("start_run", input).unwrap();
        folder.user.wait_for_runs();
        let results = folder.user.call("run_results", json!({ "run": started["run"] })).unwrap();
        common::assert_fits_its_schema(&folder.user, "run_results", &results);
        (started, results)
    };
    let (started, results) = run(json!({ "scenario": "Slow", "seed": 3 }));
    assert_eq!((results["observations"].clone(), results["length"].clone(), results["warm_up"].clone()), (json!(2), json!("04:00:00"), json!("01:00:00")), "{results:#}");
    let judged = results["expectations"].as_array().unwrap();
    assert_eq!((judged.len(), judged[0]["id"].clone(), judged[0]["verdict"].clone()), (1, json!("slow"), json!("met")), "{results:#}");
    assert_eq!(results["scenario"], "Slow");
    // It is an experiment, no check: the scenario, where nothing is random, ran by itself before.
    let check = started["checks"].as_array().unwrap().iter().find(|check| check["scenario"] == "Slow").unwrap()["run"].clone();
    assert_ne!(check, started["run"]);
    assert_eq!(scenario(&folder.status(&folder.user), "Slow")["run"], check);
    let (_, plain) = run(json!({ "length": "4:00:00" }));
    assert!(plain.get("expectations").is_none() && plain.get("scenario").is_none(), "nothing is judged: {plain:#}");
    // A scenario brings its own settings.
    for own in [json!({ "length": "1d" }), json!({ "warm_up": "1h" }), json!({ "observations": 3 }), json!({ "deterministic": true })] {
        let mut input = json!({ "model": "line.json", "scenario": "Slow" });
        input.as_object_mut().unwrap().extend(own.as_object().unwrap().clone());
        let refused = folder.user.call("start_run", input).unwrap_err();
        assert!(refused.message.contains("scenario"), "{own}: {refused}");
    }
    let refused = folder.user.call("start_run", json!({ "model": "line.json", "scenario": "Fast" })).unwrap_err();
    assert!(refused.message.contains("Slow"), "{refused}");
    // A variant changes the model first, and the scenario's values apply to that: 6 s and 20%.
    let (started, _) = run(json!({ "scenario": "Slow", "variants": [{ "label": "six", "commands": "set Press A.process_time 6" }] }));
    let variant = started["variants"][0]["run"].as_str().unwrap_or_else(|| panic!("{started:#}"));
    let results = folder.user.call("run_results", json!({ "run": variant, "objects": ["Press A"] })).unwrap();
    assert_eq!(results["expectations"][0]["verdict"], "not_met");
    assert_eq!(results["expectations"][0]["mean"], "72%", "{results:#}");
}

#[test]
fn an_agent_releasing_its_claim_or_an_experiment_runs_the_scenarios_that_run_by_themselves() {
    let folder = Folder::new("scenarios-milestones", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": [WITHOUT, WITH] }]));
    folder.let_it_fail();
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster press", "doing": "tuning" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "9" }] })).unwrap();
    let released = agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    common::assert_fits_its_schema(&agent, "release_model", &released);
    let names = |of: &Value| of["checks"].as_array().map(|checks| checks.iter().map(|check| check["scenario"].as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(names(&released), [WITHOUT], "what is random waits to be asked for: {released:#}");
    folder.settle(&agent);
    assert_eq!(scenario(&folder.status(&agent), WITHOUT)["verdict"], "met");
    // Claimed and released again with no change, nothing runs.
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster press", "doing": "looking" })).unwrap();
    assert!(names(&agent.call("release_model", json!({ "path": "line.json" })).unwrap()).is_empty());

    // Before an experiment on a model changed since, too, but not before a run without randomness.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "8" }]));
    let start = |input: Value| {
        let mut input = input;
        input["model"] = json!("line.json");
        folder.user.call("start_run", input).unwrap()
    };
    assert!(names(&start(json!({ "length": "1:00:00", "deterministic": true }))).is_empty());
    assert_eq!(names(&start(json!({ "length": "1:00:00", "observations": 2 }))), [WITHOUT]);
    folder.settle(&folder.user);
    assert!(names(&start(json!({ "length": "1:00:00", "observations": 2 }))).is_empty(), "checked as it is");
    folder.settle(&folder.user);
    // Which run by themselves is the user's to say.
    folder.user("set_scenario", json!({ "name": WITHOUT, "runs_by_itself": false }));
    folder.user("set_scenario", json!({ "name": WITH, "runs_by_itself": true, "length": "1:00:00", "observations": 2 }));
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "7" }]));
    assert_eq!(names(&start(json!({ "length": "1:00:00", "observations": 2 }))), [WITH]);
    folder.settle(&folder.user);
}

#[test]
fn an_undecided_line_says_how_many_runs_would_decide_it_and_an_agent_can_only_ask_for_them() {
    let folder = Folder::new("scenarios-undecided", json!([{ "id": "busy", "text": "Press A.failed_share since start <= 12.5%", "scenarios": [WITH] }]));
    folder.let_it_fail();
    folder.user("set_scenario", json!({ "name": WITH, "observations": 3 }));
    let checked = folder.check(&[WITH]);
    let status = &checked["status"];
    assert_eq!(verdict_in(status, "busy", WITH), "undecided", "{status:#}");
    let needed = status["next_step"]["observations"].as_u64().unwrap_or_else(|| panic!("{status:#}"));
    assert!(needed > 3);
    assert_eq!(status["next_step"]["kind"], "observe_more");
    assert!(status["next"].as_str().unwrap().contains(&format!("about {needed} runs in all would decide it")), "{status:#}");
    assert_eq!(scenario(status, WITH)["observations_needed"], needed);
    let agent = folder.agent();
    let next = folder.status(&agent)["next"].as_str().unwrap().to_string();
    assert!(next.contains("Propose that many in a request"), "{next}");
}

#[test]
fn an_accepted_request_is_met_broken_or_not_met_yet_from_its_checks_and_the_next_step_follows() {
    let folder = Folder::new("scenarios-requests", json!([]));
    let agent = folder.agent();
    assert!(folder.status(&agent)["next"].as_str().unwrap().starts_with("agree what the model must achieve"));
    agent.call("claim_model", json!({ "path": "line.json", "goal": "keep the press busy", "doing": "agreeing" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [
            { "change": "add_request", "words": "keep the press busy", "restatement": "Press A working at least 70% of the time", "drafts": [{ "id": "busy", "text": "Press A.working_share since start >= 70%" }] }
        ] }))
        .unwrap();
    let status = folder.status(&agent);
    assert_eq!(status["requests"][0]["state"], "waiting");
    assert!(status["next"].as_str().unwrap().starts_with("ask the user to answer r1"), "{status:#}");
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let status = folder.status(&agent);
    assert_eq!(status["requests"][0]["state"], "not_met_yet", "not checked yet");
    assert_eq!(status["next_step"]["kind"], "validate", "{status:#}");
    agent.call("validate_model", json!({ "path": "line.json" })).unwrap();
    let status = folder.status(&agent);
    assert!(status["next"].as_str().unwrap().starts_with("run \"Without breakdowns\": run_scenarios"), "{status:#}");
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.settle(&agent);
    let status = folder.status(&agent);
    assert_eq!(status["requests"][0]["state"], "met", "{status:#}");
    // Nothing asks for a check the user didn't agree, such as one with randomness.
    assert_eq!(status["next_step"], json!({ "kind": "done", "whose": "nobody" }), "{status:#}");
    // A change since leaves the latest check's word, until a check finds it broken.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "2" }]));
    let status = folder.status(&agent);
    assert_eq!((status["requests"][0]["state"].clone(), scenario(&status, WITHOUT)["current"].clone()), (json!("met"), json!(false)));
    folder.check(&[WITHOUT]);
    assert_eq!(folder.status(&agent)["requests"][0]["state"], "broken", "met before, not now");
    // A request whose line was never met isn't broken, only not met yet.
    folder.edit(json!([{ "change": "add_request", "words": "ship a lot", "drafts": [{ "id": "lots", "text": "Out.mus_in since start >= 10000" }] }]));
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" })).unwrap();
    folder.check(&[WITHOUT]);
    let status = folder.status(&agent);
    assert_eq!(status["requests"][1]["state"], "not_met_yet", "{status:#}");
    assert_eq!(status["expectations"][1]["verdict"], "not_met");
}

/// A check from before scenarios keeps its stage, and stays readable among the runs, but says
/// nothing of a scenario, which hasn't run.
#[test]
fn a_store_from_before_scenarios_keeps_its_checks_stages() {
    let folder = Folder::new("scenarios-upgrade", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let run = folder.check(&[WITHOUT])["runs"][0]["run"].as_str().unwrap().to_string();
    drop(folder.user);
    {
        let store = rusqlite::Connection::open(folder.folder.join(".crabsim/results.sqlite")).unwrap();
        store
            .execute_batch("UPDATE runs SET stage = 'verification', check_number = number; ALTER TABLE runs DROP COLUMN scenario; ALTER TABLE runs DROP COLUMN scenario_text; ALTER TABLE runs DROP COLUMN base_hash; PRAGMA user_version = 16;")
            .unwrap();
    }
    let user = Catalogue::open(Settings::new(&folder.folder.path, Source::Cli)).unwrap();
    let version = user.call("query_results", json!({ "sql": "SELECT user_version FROM pragma_user_version" })).unwrap();
    assert_eq!(version["rows"][0][0], 17);
    let results = user.call("run_results", json!({ "run": run })).unwrap();
    assert_eq!((results["stage"].clone(), results["expectations"][0]["verdict"].clone()), (json!("verification"), json!("met")), "{results:#}");
    assert!(results.get("scenario").is_none());
    let status = user.call("get_status", json!({ "path": "line.json" })).unwrap();
    assert_eq!(scenario(&status, WITHOUT)["summary"], "never run");
    let checked = user.call("run_scenarios", json!({ "path": "line.json", "names": [WITHOUT], "wait": 60 })).unwrap();
    assert_eq!(checked["status"]["summary"], "1 of 1 scenario met");
}

/// The next step's kind and whose move it is (spec issue 172, PR 4), beside its sentence, so the
/// window words it for the user and offers a button only when the move is the user's.
#[test]
fn the_next_step_says_what_kind_it_is_and_whose_move() {
    let folder = Folder::new("scenarios-next-kind", json!([]));
    let agent = folder.agent();
    let step = |catalogue: &Catalogue| folder.status(catalogue)["next_step"].clone();
    assert_eq!(step(&folder.user), json!({ "kind": "agree", "whose": "anyone" }));
    agent.call("claim_model", json!({ "path": "line.json", "goal": "keep the press busy", "doing": "agreeing" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "keep the press busy", "drafts": [{ "id": "busy", "text": "Press A.working_share since start >= 70%" }] }] }))
        .unwrap();
    assert_eq!(step(&folder.user), json!({ "kind": "answer", "whose": "user", "requests": ["r1"] }));
    assert_eq!(step(&agent), json!({ "kind": "answer", "whose": "user", "requests": ["r1"] }), "the same for the agent, whose sentence differs");
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "ask_for_changes", "comment": "75%" })).unwrap();
    assert_eq!(step(&folder.user), json!({ "kind": "revise", "whose": "agent", "agent": "test-harness", "requests": ["r1"] }));
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "set_draft", "request": "r1", "id": "busy", "text": "Press A.working_share since start >= 75%" }] })).unwrap();
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.settle(&agent);
    assert_eq!(step(&folder.user), json!({ "kind": "done", "whose": "nobody" }), "met in the one scenario anything agreed counts in");
    // The model changed since its check.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "8.1" }]));
    assert_eq!(step(&folder.user), json!({ "kind": "check", "whose": "anyone", "scenarios": [WITHOUT] }));
    folder.edit(json!([{ "change": "add_expectation", "id": "low", "text": "Out.mean_lead_time_s since start >= 20s" }]));
    folder.check(&[WITHOUT]);
    assert_eq!(step(&folder.user), json!({ "kind": "change_model", "whose": "anyone", "scenarios": [WITHOUT], "lines": ["low"] }));
    // crabsim works out a line can't be met before anything runs.
    folder.edit(json!([{ "change": "add_expectation", "id": "fast", "text": "Out.throughput_per_hour since start >= 400/h" }]));
    assert_eq!(step(&folder.user), json!({ "kind": "cannot_be_met", "whose": "anyone", "lines": ["fast"] }));
    folder.edit(json!([
        { "change": "remove_expectation", "id": "fast" },
        { "change": "remove_expectation", "id": "low" },
        { "change": "add_expectation", "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "scenarios": [WITH], "source": "the plan" }
    ]));
    folder.check(&[WITHOUT]);
    assert_eq!(step(&folder.user), json!({ "kind": "check", "whose": "anyone", "scenarios": [WITH] }));
    folder.check(&[WITH]);
    assert_eq!(step(&folder.user), json!({ "kind": "done", "whose": "nobody" }));
    // A model with problems can't be checked.
    let mut broken: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    broken["instances"][1]["class"] = json!("Nothing");
    folder.user.call("write_model", json!({ "path": "line.json", "text": broken.to_string(), "overwrite": true })).unwrap();
    assert_eq!(step(&folder.user), json!({ "kind": "fix_problems", "whose": "anyone" }));
}

/// What each line's verdict rests on, for the window to unfold (spec issue 172, PR 4): its
/// assumptions, the run that judged it in each scenario, a reference figure's interval and band,
/// and where a limit was first broken.
#[test]
fn each_line_says_what_judged_it_and_how() {
    let folder = Folder::new(
        "scenarios-line-details",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%", "assumptions": "one shift", "source": "the plan", "scenarios": [WITHOUT, WITH] },
            { "id": "quick", "text": "Out.entering_mu.lead_time_s <= 5s" },
            { "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "scenarios": [WITH], "source": "the MES" }
        ]),
    );
    folder.user("set_scenario", json!({ "name": WITH, "observations": 2 }));
    let checked = folder.check(&[]);
    let status = &checked["status"];
    let busy = expectation(status, "busy");
    assert_eq!((busy["assumptions"].clone(), busy["source"].clone()), (json!("one shift"), json!("the plan")));
    for place in [0, 1] {
        assert_eq!(busy["scenarios"][place]["run"], checked["runs"][place]["run"], "each by the run that judged it: {status:#}");
    }
    let quick = expectation(status, "quick");
    assert_eq!(quick["verdict"], "not_met");
    let first = &quick["scenarios"][0]["violation"];
    assert_eq!((first["object"].clone(), first["mu"].clone(), first["value"].clone()), (json!("Out"), json!(1), json!("00:00:08")), "{quick:#}");
    let rate = expectation(status, "rate");
    assert_eq!(rate["band"], json!(["342/h", "378/h"]), "{rate:#}");
    assert!(rate["scenarios"][0]["ci95"].is_array(), "{rate:#}");
    assert!(scenario(status, WITH)["checked_at"].as_str().is_some_and(|at| at.ends_with('Z')), "{status:#}");
}

#[test]
fn a_status_folds_what_is_finished_and_gives_whole_what_it_is_asked_for() {
    let folder = Folder::new(
        "scenarios-folded",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%" },
            { "id": "busier", "text": "Press A.working_share since start >= 90%" }
        ]),
    );
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a busy press", "doing": "agreeing" })).unwrap();
    for (words, id, text) in [
        ("ship enough", "out", "Out.mus_in since start >= 8000"),
        ("ship everything", "all", "Out.mus_in since start >= 9000"),
        ("keep the press idle now and then", "idle", "Press A.idle_share since start >= 10%"),
    ] {
        common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": words, "drafts": [{ "id": id, "text": text }] }] })).unwrap();
    }
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r2", "answer": "decline", "comment": "a day has only 8640 s" })).unwrap();
    folder.check(&[WITHOUT]);

    // Only what waits or isn't met comes whole.
    let status = folder.user.call("get_status", json!({ "path": "line.json" })).unwrap();
    common::assert_fits_its_schema(&folder.user, "get_status", &status);
    let ids = |list: &Value| list.as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&status["requests"]), ["r3"], "{status:#}");
    assert_eq!(status["folded_requests"], json!(["r1: met, lines out", "r2: declined"]));
    assert_eq!(ids(&status["expectations"]), ["busier"], "{status:#}");
    assert_eq!(
        status["folded_expectations"],
        json!(["busy: Press A.working_share since start >= 70%; met in \"Without breakdowns\": 79.99%", "out: Out.mus_in since start >= 8000; met in \"Without breakdowns\": 8639"]),
        "{status:#}"
    );
    // The next step is worked out from everything, folded or not.
    let full = folder.status(&folder.user);
    assert_eq!(status["next"], full["next"]);
    assert_eq!(full.get("folded_requests"), None, "full folds nothing");
    assert_eq!((ids(&full["requests"]).len(), ids(&full["expectations"]).len()), (3, 3));

    // `show` gives the named ones whole, in their places.
    let shown = folder.user.call("get_status", json!({ "path": "line.json", "show": ["r2", "busy"] })).unwrap();
    assert_eq!(ids(&shown["requests"]), ["r2", "r3"]);
    assert_eq!(shown["folded_requests"], json!(["r1: met, lines out"]));
    assert_eq!(ids(&shown["expectations"]), ["busy", "busier"]);
    assert_eq!(shown["requests"][0]["thread"][0]["comment"], "a day has only 8640 s");
    let refused = folder.user.call("get_status", json!({ "path": "line.json", "show": ["r9", "busy", "idle"] })).unwrap_err();
    assert_eq!(refused.kind, crabsim_catalogue::ErrorKind::InvalidInput);
    assert!(refused.message.contains("`show` names r9, idle, which are neither"), "a waiting request's draft isn't an agreed line: {}", refused.message);
    // A refused `show` gives an agent none of the answers it hadn't been given, so it loses none.
    assert!(agent.call("get_status", json!({ "path": "line.json", "show": ["r9"] })).is_err());
    let answers = agent.call("get_status", json!({ "path": "line.json" })).unwrap()["unseen_answers"].clone();
    assert_eq!(answers.as_array().map(Vec::len), Some(2), "r1's and r2's answers: {answers:#}");
    assert!(agent.call("run_scenarios", json!({ "path": "line.json", "show": ["r9"] })).is_err());

    // run_scenarios' status folds alike.
    let checked = folder.user.call("run_scenarios", json!({ "path": "line.json", "wait": 60 })).unwrap();
    common::assert_fits_its_schema(&folder.user, "run_scenarios", &checked);
    assert_eq!((checked["status"]["folded_requests"].clone(), ids(&checked["status"]["requests"])), (status["folded_requests"].clone(), vec!["r3".to_string()]));
    let full = folder.user.call("run_scenarios", json!({ "path": "line.json", "full": true })).unwrap();
    assert_eq!(ids(&full["status"]["requests"]).len(), 3);
}

/// The bytes of `get_status` with `finished` requests accepted, each with one line met, and one
/// waiting, folded and full.
fn status_sizes(finished: usize) -> (usize, usize) {
    let folder = Folder::new(&format!("scenarios-size-{finished}"), json!([]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a busy press", "doing": "agreeing" })).unwrap();
    for n in 1..=finished + 1 {
        let words = format!("ship at least {n}00 MUs a day, request {n} of a long conversation with the user about what the line must do");
        let draft = json!({ "id": format!("out{n}"), "text": format!("Out.mus_in since start >= {n}00"), "assumptions": "one shift", "source": "the user's words" });
        common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": words, "restatement": words, "drafts": [draft] }] })).unwrap();
        if n <= finished {
            folder.user.call("answer_request", json!({ "path": "line.json", "request": format!("r{n}"), "answer": "accept", "comment": "yes, that is what I meant" })).unwrap();
        }
    }
    folder.check(&[WITHOUT]);
    let size = |input: Value| folder.user.call("get_status", input).unwrap().to_string().len();
    (size(json!({ "path": "line.json" })), size(json!({ "path": "line.json", "full": true })))
}

#[test]
fn what_an_agent_reads_of_a_status_grows_by_a_line_or_two_for_each_finished_request() {
    let (few, few_full) = status_sizes(2);
    let (many, many_full) = status_sizes(10);
    let (folded, full) = ((many - few) / 8, (many_full - few_full) / 8);
    // Each finished request is its line and its agreed line's, 72 bytes on 2026-12-02, where whole
    // it is its words, restatement, draft, thread and agreed line, 773 bytes.
    assert!(folded <= 100, "{folded} bytes a finished request folded, {full} whole");
    assert!(full >= 6 * folded, "{folded} bytes a finished request folded, {full} whole");
    assert!(many <= 2_400, "{many} bytes folded with 10 finished requests, {many_full} whole");
}
