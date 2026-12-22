//! Stages (ADR 0030), through `call(name, JSON)`: checks of the verification and validation
//! stages, a model's stage dropping back only when a check finds a change broke it, verification
//! at its milestones and not after every change, and get_status's requests and next step.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

/// Source every 10 s, Press A 8 s, so it works 80% of the time, then a Drain.
fn line(expectations: Value) -> String {
    json!({
        "format_version": 3,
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

    /// Checks a stage and waits for it.
    fn check(&self, stage: &str) -> Value {
        let checked = self.user.call("check_stage", json!({ "path": "line.json", "stage": stage, "wait": 60, "full": true })).unwrap();
        common::assert_fits_its_schema(&self.user, "check_stage", &checked);
        checked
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

#[test]
fn a_model_is_verified_and_drops_back_only_once_a_check_finds_a_change_broke_it() {
    let folder = Folder::new("stages-verify", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    assert_eq!(folder.status(&folder.user)["stage"], "draft");
    assert_eq!(folder.status(&folder.user)["verification"]["summary"], "never checked");
    let checked = folder.check("verification");
    assert_eq!(checked["started"], true);
    assert_eq!(checked["status"]["stage"], "verified", "{checked:#}");
    assert_eq!(checked["status"]["verification"]["current"], true);
    assert_eq!(expectation(&checked["status"], "busy")["verdict"], "met");
    assert_eq!(expectation(&checked["status"], "busy")["found"], "79.99%", "the share of the day after the first MU's arrival");
    // Checking again as it is gives the same check.
    let again = folder.check("verification");
    assert_eq!((again["started"].clone(), again["runs"].clone()), (json!(false), checked["runs"].clone()));

    // A change isn't checked by itself, so the stage stays, not checked since that change.
    let before = folder.runs();
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "5" }]));
    assert_eq!(folder.runs(), before, "no check after a change");
    let status = folder.status(&folder.user);
    assert_eq!(status["stage"], "verified");
    assert_eq!(status["verification"]["current"], false);
    let change = status["verification"]["not_checked_since"].as_i64().expect("a change since");
    assert!(status["verification"]["summary"].as_str().unwrap().ends_with(&format!("not checked since change {change}")), "{status:#}");
    assert_eq!(expectation(&status, "busy")["current"], false);
    // At 5 s a Press fed every 10 s works at most half the time, which crabsim says before a
    // check finds it.
    assert!(status["next"].as_str().unwrap().starts_with("crabsim works out that busy can't be met as the model is"), "{status:#}");
    // Checked, it drops back.
    let checked = folder.check("verification");
    assert_eq!(checked["status"]["stage"], "draft");
    assert_eq!(expectation(&checked["status"], "busy")["verdict"], "not_met");
    assert!(checked["status"]["next"].as_str().unwrap().contains("busy"), "{checked:#}");
    // Undone, the file is as it was when verified, which counts at once.
    folder.user.call("undo_model", json!({ "path": "line.json" })).unwrap();
    let status = folder.status(&folder.user);
    assert_eq!((status["stage"].clone(), status["verification"]["current"].clone()), (json!("draft"), json!(false)), "the latest check is of the 5 s version");
    let checked = folder.check("verification");
    assert_eq!(checked["status"]["stage"], "verified");
}

#[test]
fn only_what_is_agreed_makes_a_stage_and_validation_comes_after_verification() {
    let folder = Folder::new("stages-validate", json!([]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a busy press", "doing": "agreeing" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": "keep it busy and shipping", "drafts": [
            { "id": "busy", "text": "Press A.working_share since start >= 70%" },
            { "id": "rate", "text": "model.throughput_per_hour since start >= 300/h", "stage": "validation", "observations": 3 }
        ] }] }))
        .unwrap();
    let checked = folder.check("verification");
    let r1 = &checked["status"]["requests"][0];
    assert_eq!(r1["drafts"][0]["verdict"], "met", "a draft is judged: {checked:#}");
    assert_eq!(checked["status"]["stage"], "draft", "but no stage rests on it");
    assert!(checked["status"]["next"].as_str().unwrap().starts_with("answer r1"), "{checked:#}");
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let status = folder.status(&folder.user);
    assert_eq!((status["stage"].clone(), status["verification"]["current"].clone()), (json!("verified"), json!(true)), "the check stays current: {status:#}");
    let validated = folder.check("validation");
    assert_eq!(validated["runs"].as_array().unwrap().len(), 1);
    assert_eq!(validated["status"]["stage"], "validated", "{validated:#}");
    assert_eq!(validated["status"]["validation"]["settings"]["observations"], 10, "the stage's own");
    assert!(validated["status"]["next"].as_str().unwrap().starts_with("nothing: every agreed expectation is met"));
    // The validation run had randomness and its expectation's own observations.
    let run = validated["runs"][0].as_str().unwrap();
    let rows = folder.user.call("query_results", json!({ "sql": format!("SELECT deterministic, observations, stage FROM runs WHERE id = '{run}'") })).unwrap();
    assert_eq!(rows["rows"][0], json!([0, 3, "validation"]));
}

#[test]
fn expectations_checked_otherwise_than_their_stage_get_a_run_of_their_own() {
    let folder = Folder::new(
        "stages-groups",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%" },
            { "id": "night", "text": "Out.mus_in since start >= 2000", "length": "7d" }
        ]),
    );
    let checked = folder.check("verification");
    let runs = checked["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(checked["status"]["stage"], "verified", "{checked:#}");
    for run in runs {
        let results = folder.user.call("run_results", json!({ "run": run })).unwrap();
        assert_eq!(results["expectations"].as_array().unwrap().len(), 1, "each run judges its own: {results:#}");
    }
}

#[test]
fn an_agent_releasing_its_claim_or_an_experiment_has_the_model_verified_if_it_isnt_as_it_is() {
    let folder = Folder::new("stages-milestones", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster press", "doing": "tuning" })).unwrap();
    common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "9" }] })).unwrap();
    let released = agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    let verifying = released["verification"].as_array().expect("verifying").len();
    assert_eq!(verifying, 1, "{released:#}");
    folder.settle(&agent);
    assert_eq!(folder.status(&agent)["stage"], "verified");
    // Claimed and released again with no change, nothing runs.
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster press", "doing": "looking" })).unwrap();
    assert!(agent.call("release_model", json!({ "path": "line.json" })).unwrap().get("verification").is_none());

    // An experiment on a model changed since is verified first, a deterministic run isn't.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "8" }]));
    let deterministic = folder.user.call("start_run", json!({ "model": "line.json", "length": "1:00:00", "deterministic": true })).unwrap();
    assert!(deterministic.get("verification").is_none(), "{deterministic:#}");
    let experiment = folder.user.call("start_run", json!({ "model": "line.json", "length": "1:00:00", "observations": 2 })).unwrap();
    assert_eq!(experiment["verification"].as_array().unwrap().len(), 1, "{experiment:#}");
    folder.settle(&folder.user);
    let status = folder.status(&folder.user);
    assert_eq!((status["stage"].clone(), status["verification"]["current"].clone()), (json!("verified"), json!(true)));
    let experiment = folder.user.call("start_run", json!({ "model": "line.json", "length": "1:00:00", "observations": 2 })).unwrap();
    assert!(experiment.get("verification").is_none(), "verified as it is: {experiment:#}");
    folder.settle(&folder.user);
}

#[test]
fn a_check_of_drafts_alone_says_how_they_went_and_that_nothing_is_agreed_yet() {
    let folder = Folder::new("stages-drafts-only", json!([]));
    let agent = folder.agent();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "keep the press busy", "doing": "agreeing" })).unwrap();
    let propose = |words: &str, id: &str, text: &str| {
        common::edit(&agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "words": words, "drafts": [{ "id": id, "text": text }] }] })).unwrap();
    };
    propose("keep the press busy", "busy", "Press A.working_share since start >= 70%");
    let checked = folder.check("verification");
    let summary = |checked: &Value| checked["status"]["verification"]["summary"].as_str().unwrap().to_string();
    let run = |checked: &Value| checked["runs"][0].as_str().unwrap().to_string();
    // Drafts count for no stage, so the stage isn't met, but nothing failed either.
    assert_eq!(checked["status"]["stage"], "draft");
    assert_eq!(summary(&checked), format!("drafts met by {}; nothing agreed yet", run(&checked)), "{checked:#}");
    propose("ship a lot", "lots", "Out.mus_in since start >= 10000");
    let checked = folder.check("verification");
    assert_eq!(summary(&checked), format!("drafts not all met by {}; nothing agreed yet", run(&checked)), "{checked:#}");
    // Once a line is agreed, the stage is met or not by the agreed lines alone.
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let status = folder.status(&folder.user);
    assert_eq!(status["verification"]["summary"], format!("met by {}", run(&checked)), "{status:#}");
    folder.settle(&agent);
}

#[test]
fn an_accepted_request_is_met_broken_or_not_met_yet_from_its_checks_and_the_next_step_follows() {
    let folder = Folder::new("stages-requests", json!([]));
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
    assert!(status["next"].as_str().unwrap().starts_with("check the verification stage"), "{status:#}");
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    folder.settle(&agent);
    let status = folder.status(&agent);
    assert_eq!(status["requests"][0]["state"], "met", "{status:#}");
    // The next step is what to do, as every other is: the stage is the status's `stage`.
    let next = status["next"].as_str().unwrap();
    assert!(next.starts_with("validate `line.json`: add randomness") && !next.contains("verified"), "{status:#}");
    // A change since leaves the latest check's word, until a check finds it broken.
    folder.edit(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "2" }]));
    let status = folder.status(&agent);
    assert_eq!((status["requests"][0]["state"].clone(), status["verification"]["current"].clone()), (json!("met"), json!(false)));
    folder.check("verification");
    assert_eq!(folder.status(&agent)["requests"][0]["state"], "broken", "met before, not now");
    // A request whose line was never met isn't broken, only not met yet.
    folder.edit(json!([{ "change": "add_request", "words": "ship a lot", "drafts": [{ "id": "lots", "text": "Out.mus_in since start >= 10000" }] }]));
    folder.user.call("answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" })).unwrap();
    folder.check("verification");
    let status = folder.status(&agent);
    assert_eq!(status["requests"][1]["state"], "not_met_yet", "{status:#}");
    assert_eq!(status["expectations"][1]["verdict"], "not_met");
}

#[test]
fn a_store_of_the_eighth_version_gains_the_columns_of_stages_checks() {
    let folder = Folder::new("stages-upgrade", json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]));
    folder.check("verification");
    drop(folder.user);
    {
        let store = rusqlite::Connection::open(folder.folder.join(".crabsim/results.sqlite")).unwrap();
        store
            .execute_batch("ALTER TABLE runs DROP COLUMN stage; ALTER TABLE runs DROP COLUMN check_number; ALTER TABLE runs DROP COLUMN checked_change; ALTER TABLE runs DROP COLUMN expectations; PRAGMA user_version = 8;")
            .unwrap();
    }
    let user = Catalogue::open(Settings::new(&folder.folder.path, Source::Cli)).unwrap();
    let version = user.call("query_results", json!({ "sql": "SELECT user_version FROM pragma_user_version" })).unwrap();
    assert_eq!(version["rows"][0][0], 16);
    // The old run was an experiment, so the model is unchecked until checked again.
    let status = user.call("get_status", json!({ "path": "line.json" })).unwrap();
    assert_eq!(status["verification"]["summary"], "never checked");
    let checked = user.call("check_stage", json!({ "path": "line.json", "wait": 60 })).unwrap();
    assert_eq!(checked["status"]["stage"], "verified");
}

/// The next step's kind and whose move it is (spec issue 172, PR 4), beside its sentence, so the
/// window words it for the user and offers a button only when the move is the user's.
#[test]
fn the_next_step_says_what_kind_it_is_and_whose_move() {
    let folder = Folder::new("stages-next-kind", json!([]));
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
    assert_eq!(step(&folder.user), json!({ "kind": "add_validation", "whose": "anyone" }), "verified, with nothing to validate");
    // The model changed since its check.
    folder.edit(json!([{ "change": "move_instance", "name": "Out", "position": { "x": 9, "y": 0 } }]));
    assert_eq!(step(&folder.user), json!({ "kind": "check", "whose": "anyone", "stage": "verification" }));
    folder.edit(json!([{ "change": "add_expectation", "id": "low", "text": "Out.mean_lead_time_s since start >= 20s" }]));
    folder.check("verification");
    assert_eq!(step(&folder.user), json!({ "kind": "change_model", "whose": "anyone", "stage": "verification", "lines": ["low"] }));
    // crabsim works out a line can't be met before anything runs.
    folder.edit(json!([{ "change": "add_expectation", "id": "fast", "text": "Out.throughput_per_hour since start >= 400/h" }]));
    assert_eq!(step(&folder.user), json!({ "kind": "cannot_be_met", "whose": "anyone", "lines": ["fast"] }));
    folder.edit(json!([
        { "change": "remove_expectation", "id": "fast" },
        { "change": "remove_expectation", "id": "low" },
        { "change": "add_expectation", "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "stage": "validation", "source": "the plan" }
    ]));
    assert_eq!(step(&folder.user), json!({ "kind": "check", "whose": "anyone", "stage": "validation" }));
    folder.check("validation");
    assert_eq!(step(&folder.user), json!({ "kind": "done", "whose": "nobody" }));
    // A model with problems can't be checked.
    let mut broken: Value = serde_json::from_str(&folder.folder.read("line.json")).unwrap();
    broken["instances"][1]["class"] = json!("Nothing");
    folder.user.call("write_model", json!({ "path": "line.json", "text": broken.to_string(), "overwrite": true })).unwrap();
    assert_eq!(step(&folder.user), json!({ "kind": "fix_problems", "whose": "anyone" }));
}

/// What each line's verdict rests on, for the window to unfold (spec issue 172, PR 4): its
/// assumptions, its own check settings, the run that judged it, a reference figure's interval and
/// band, and where a limit was first broken.
#[test]
fn each_line_says_what_judged_it_and_how() {
    let folder = Folder::new(
        "stages-line-details",
        json!([
            { "id": "busy", "text": "Press A.working_share since start >= 70%", "assumptions": "one shift", "source": "the plan" },
            { "id": "quick", "text": "Out.entering_mu.lead_time_s <= 5s" },
            { "id": "week", "text": "Out.mus_in since start >= 2000", "length": "7d" },
            { "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "stage": "validation", "source": "the MES" }
        ]),
    );
    let verified = folder.check("verification");
    folder.check("validation");
    let status = folder.status(&folder.user);
    let runs = verified["runs"].as_array().unwrap();
    let busy = expectation(&status, "busy");
    assert_eq!((busy["assumptions"].clone(), busy["source"].clone()), (json!("one shift"), json!("the plan")));
    assert!(busy.get("settings").is_none(), "checked as its stage is: {busy:#}");
    let week = expectation(&status, "week");
    assert_eq!(week["settings"], json!({ "length": "7d 00:00:00", "warm_up": "00:00:00", "observations": 1 }), "{week:#}");
    assert!(runs.contains(&week["run"]) && runs.contains(&busy["run"]) && week["run"] != busy["run"], "each by the run that judged it: {status:#}");
    let quick = expectation(&status, "quick");
    assert_eq!(quick["verdict"], "not_met");
    let first = &quick["violation"];
    assert_eq!((first["object"].clone(), first["mu"].clone(), first["value"].clone()), (json!("Out"), json!(1), json!("00:00:08")), "{quick:#}");
    let rate = expectation(&status, "rate");
    assert_eq!(rate["band"], json!(["342/h", "378/h"]), "{rate:#}");
    assert!(rate["ci95"].is_array(), "{rate:#}");
    assert_eq!(rate["run"], status["validation"]["runs"][0]);
    assert!(status["validation"]["checked_at"].as_str().is_some_and(|at| at.ends_with('Z')), "{status:#}");
}

#[test]
fn a_status_folds_what_is_finished_and_gives_whole_what_it_is_asked_for() {
    let folder = Folder::new(
        "stages-folded",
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
    folder.check("verification");

    // Only what waits or isn't met comes whole.
    let status = folder.user.call("get_status", json!({ "path": "line.json" })).unwrap();
    common::assert_fits_its_schema(&folder.user, "get_status", &status);
    let ids = |list: &Value| list.as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&status["requests"]), ["r3"], "{status:#}");
    assert_eq!(status["folded_requests"], json!(["r1: met, lines out", "r2: declined"]));
    assert_eq!(ids(&status["expectations"]), ["busier"], "{status:#}");
    assert_eq!(
        status["folded_expectations"],
        json!(["busy: Press A.working_share since start >= 70%; met: 79.99%", "out: Out.mus_in since start >= 8000; met: 8639"]),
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
    assert!(agent.call("check_stage", json!({ "path": "line.json", "show": ["r9"] })).is_err());

    // check_stage's status folds alike.
    let checked = folder.user.call("check_stage", json!({ "path": "line.json", "wait": 60 })).unwrap();
    common::assert_fits_its_schema(&folder.user, "check_stage", &checked);
    assert_eq!((checked["status"]["folded_requests"].clone(), ids(&checked["status"]["requests"])), (status["folded_requests"].clone(), vec!["r3".to_string()]));
    let full = folder.user.call("check_stage", json!({ "path": "line.json", "full": true })).unwrap();
    assert_eq!(ids(&full["status"]["requests"]).len(), 3);
}

/// The bytes of `get_status` with `finished` requests accepted, each with one line met, and one
/// waiting, folded and full.
fn status_sizes(finished: usize) -> (usize, usize) {
    let folder = Folder::new(&format!("stages-size-{finished}"), json!([]));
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
    folder.check("verification");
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
