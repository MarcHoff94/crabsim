//! The logic of What the model must do (ADR 0030, ADR 0043, spec issue 386): where the open model
//! stands, opening a model running the scenarios that run by themselves, the user answering an
//! agent's requests while the agent holds the file, changing and removing drafts past its claim,
//! the user's own expectations and scenarios, running scenarios, removing requests, and the next
//! step and the scenarios' blocks as the window words and groups them. An agent is
//! played by a catalogue opened as `Source::Mcp`. No window.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::layout_rules::Rules;
use crabsim_window::scenarios::ScenarioEdit;
use crabsim_window::status::{check_line, line_key, line_parts, mix_words, CheckSettings, LineChecks, LineEdit, NextButton, Row, RunGiven, Status, StatusAction, StatusTab, ToDecide, Tone};
use crabsim_window::workspace::{DraftRefusal, Refusal, Workspace};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Source every 10 s and a Press of 8 s, working 80% of the time.
const LINE: &str = r#"{"format_version":4,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Press","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Press","exit":1,"entrance":1},
  {"from":"Press","to":"Out","exit":1,"entrance":1}],
  "scenarios":[
  {"name":"Without breakdowns","changes":[{"all":true,"attribute":"breakdowns","value":"off"}]},
  {"name":"With breakdowns","length":"8h","observations":3}],
  "expectations":[{"id":"busy","text":"Press.working_share since start >= 70%","scenarios":["Without breakdowns"]}]}"#;
const WITHOUT: &str = "Without breakdowns";
const WITH: &str = "With breakdowns";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-status-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn opening_a_model_runs_what_runs_by_itself_and_the_status_says_where_it_stands() {
    let folder = Folder::new("open");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let status = workspace.status().unwrap();
    assert_eq!(status.summary, "1 of 1 scenario met", "{status:#?}");
    let [without, with] = &status.scenarios[..] else { panic!("two scenarios: {status:#?}") };
    assert!(without.current && without.is_met() && without.judges);
    assert_eq!(without.verdict_text(), ("met".to_string(), Tone::Met));
    assert_eq!(without.settings.as_ref().unwrap().words(), "1 day, 1 run", "nothing is random in it");
    assert_eq!((with.run.clone(), with.verdict_text().0.as_str()), (None, "no expectations yet"), "nothing counts in it, so nothing ran it");
    assert_eq!(with.settings.as_ref().unwrap().words(), "8 h, average of 3 runs");
    assert_eq!(status.runnable(), [WITHOUT]);
    let inside = status.expectations[0].inside(WITHOUT).unwrap();
    assert_eq!((inside.verdict_text(), inside.run.as_deref()), (("met".to_string(), Tone::Met), Some("run-1")));
    // Opened again as it is, it isn't run again.
    assert!(workspace.open_model("line.json"));
    assert!(!workspace.status().unwrap().checking());
    let given = workspace.run_scenarios(&[WITHOUT.to_string()]).unwrap();
    assert_eq!(given, RunGiven { runs: vec![(WITHOUT.to_string(), "run-1".to_string())], started: Vec::new() }, "the same check");
    // Run pressed again says so, rather than that it is running (issue 381).
    let mut tab = StatusTab::new();
    tab.run_given(&given, Some(&status));
    tab.follow_check(&status);
    assert_eq!(tab.note(), Some("\"Without breakdowns\" was run already as it is, by run-1"));
}

#[test]
fn the_user_answers_what_an_agent_proposed_while_it_holds_the_file() {
    let folder = Folder::new("answer");
    let agent = Catalogue::open(for_tests::settings(&folder.0, Source::Mcp)).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "proposing" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "words": "ship 300 an hour", "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h", "scenarios": ["Without breakdowns"] }] })).unwrap();
    agent
        .call("add_request", json!({ "path": "line.json", "reason": "the press could wear", "drafts": [{ "id": "wear", "text": "Press.failed_share since start <= 5%", "scenarios": ["With breakdowns"] }, { "removes": "busy" }] }))
        .unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let status = workspace.status().unwrap();
    assert_eq!(status.to_answer(), ["r1", "r2"]);
    assert_eq!(status.requests[0].origin(), "\"ship 300 an hour\"");
    assert_eq!(status.requests[1].origin(), "test-harness's own suggestion: the press could wear");
    assert_eq!((status.requests[1].removes.clone(), status.requests[0].state_text()), (vec!["busy".to_string()], "waiting for your answer".to_string()));
    assert_eq!(status.requests[0].drafts[0].inside(WITHOUT).unwrap().verdict.as_deref(), Some("met"), "opening it ran the drafts too");
    assert_eq!(status.unrequested().iter().map(|expectation| expectation.id.as_str()).collect::<Vec<_>>(), ["busy"], "the user's own");
    // Accepting isn't a change to the model: the check stays current.
    workspace.answer("r1", "accept", None).unwrap();
    let status = workspace.status().unwrap();
    assert!(status.scenario(WITHOUT).unwrap().current, "{status:#?}");
    assert_eq!(status.requests[0].state_text(), "accepted, met");
    assert_eq!(status.expectations_of(&status.requests[0]).iter().map(|expectation| expectation.id.as_str()).collect::<Vec<_>>(), ["out"]);
    // Asking for changes says which, and the agent then revises without reading again.
    assert!(workspace.answer("r2", "ask_for_changes", None).is_err());
    workspace.answer("r2", "ask_for_changes", Some("keep busy")).unwrap();
    let r2 = workspace.status().unwrap().requests[1].clone();
    assert_eq!((r2.state_text(), r2.thread[0].text()), ("waiting for its agent to work in your changes".to_string(), "user asked for changes: keep busy".to_string()));
    agent.call("remove_draft", json!({ "path": "line.json", "request": "r2", "id": "busy" })).unwrap();
    let status = workspace.status().unwrap();
    assert_eq!(status.to_answer(), ["r2"]);
    assert_eq!(status.requests[1].thread[1].text(), "test-harness: took out the removal of `busy`");
    // Declined, it folds away with its reason.
    workspace.answer("r2", "decline", Some("it never wears")).unwrap();
    let status = workspace.status().unwrap();
    assert!(status.requests[1].folded() && status.to_answer().is_empty(), "{status:#?}");
    // The answers were the user's, and the agent still holds its claim.
    let editors = workspace.editors().unwrap();
    assert!(editors.files.iter().any(|file| file.path == "line.json" && file.claim.is_some()));
    // Nothing agreed counts with breakdowns, so there is nothing to run it for by itself.
    assert_eq!(status.runnable(), [WITHOUT]);
}

#[test]
fn an_expectation_the_model_cant_meet_says_why_before_anything_runs() {
    let folder = Folder::new("bounds");
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    let fast = LINE.replace(r#""id":"busy","text":"Press.working_share since start >= 70%""#, r#""id":"fast","text":"Out.throughput_per_hour since start >= 400/h""#);
    user.call("write_model", json!({ "path": "fast.json", "text": fast })).unwrap();
    drop(user);
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("fast.json"));
    let status = workspace.status().unwrap();
    let why = status.expectations[0].scenarios[0].cannot_be_met.as_deref().expect("a bound");
    assert!(why.contains("360/h"), "{why}");
    assert!(status.next.starts_with("crabsim works out that fast can't be met as the model is"), "{}", status.next);
}

/// An agent's catalogue on the folder, claiming `line.json`.
fn agent_on(folder: &Folder) -> Catalogue {
    let agent = Catalogue::open(for_tests::settings(&folder.0, Source::Mcp)).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "proposing" })).unwrap();
    agent
}

/// The Status window's drafts (spec issue 172, PR 4): the user changes and removes a waiting
/// request's drafts in place while the agent holds the model, which keeps its claim and carries on
/// without reading the model again, and Save is refused with the agent's new text once it revised
/// the draft meanwhile.
#[test]
fn the_user_changes_and_removes_drafts_in_place_past_the_agents_claim() {
    let folder = Folder::new("drafts");
    let agent = agent_on(&folder);
    agent
        .call("add_request", json!({ "path": "line.json", "words": "ship 300 an hour", "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h", "scenarios": ["Without breakdowns"] }, { "id": "wear", "text": "Press.failed_share since start <= 5%", "scenarios": ["With breakdowns"] }] }))
        .unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    assert_eq!(workspace.waiting_for_user(), 1, "the top bar's count");
    let was = "model.throughput_per_hour since start >= 300/h";
    workspace.change_draft("r1", "out", was, "model.throughput_per_hour since start >= 340/h").unwrap();
    workspace.remove_draft("r1", "wear", "Press.failed_share since start <= 5%").unwrap();
    let r1 = workspace.status().unwrap().requests[0].clone();
    assert_eq!(r1.drafts.iter().map(|draft| draft.text.as_str()).collect::<Vec<_>>(), ["model.throughput_per_hour since start >= 340/h"]);
    assert_eq!(r1.thread.last().unwrap().text(), "user: took out `wear`");
    // The agent carries on, and revises the draft meanwhile.
    agent.call("set_draft", json!({ "path": "line.json", "request": "r1", "id": "out", "draft": { "text": "model.throughput_per_hour since start >= 320/h" } })).unwrap();
    let refused = workspace.change_draft("r1", "out", "model.throughput_per_hour since start >= 340/h", "model.throughput_per_hour since start >= 350/h").unwrap_err();
    assert_eq!(refused, DraftRefusal::Revised("model.throughput_per_hour since start >= 320/h".to_string()));
    // A line that can't be read is refused, saying why.
    let DraftRefusal::Refused(Refusal::Invalid(why)) = workspace.change_draft("r1", "out", "model.throughput_per_hour since start >= 320/h", "model.throughput_per_hour >= 1").unwrap_err() else { panic!("refused as invalid") };
    assert!(why.contains("scope"), "{why}");
    let editors = workspace.editors().unwrap();
    assert!(editors.files.iter().any(|file| file.path == "line.json" && file.claim.is_some()), "the agent still holds it");
}

/// The user's own expectations and scenarios change from the window, asking for a take-over while
/// an agent holds the model, as every other change of the user's does.
#[test]
fn the_users_own_lines_and_scenarios_change_past_an_agent_only_as_a_take_over() {
    let folder = Folder::new("own-lines");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let mut line = LineEdit::new(WITH);
    line.text = "Out.throughput_per_hour since start = 360/h ± 5%".to_string();
    line.source = "the MES".to_string();
    workspace.add_line(&line, false).unwrap();
    let status = workspace.status().unwrap();
    let added = status.expectations.iter().find(|expectation| expectation.inside(WITH).is_some()).expect("added").clone();
    assert_eq!((added.request.clone(), added.source.as_deref(), added.scenarios.len()), (None, Some("the MES"), 1), "{added:#?}");
    // An agent claims the model: each change asks for a take-over, which then goes through.
    let _agent = agent_on(&folder);
    let mut changed = LineEdit::of(&added, WITH);
    changed.text = "Out.throughput_per_hour since start = 355/h ± 5%".to_string();
    changed.source.clear();
    let all = [WITHOUT.to_string(), WITH.to_string()];
    changed.count_in(WITHOUT, true, &all);
    assert!(matches!(workspace.change_line(&added.id, &changed, false), Err(Refusal::NotEditor(_))));
    workspace.change_line(&added.id, &changed, true).unwrap();
    let status = workspace.status().unwrap();
    let now = status.expectations.iter().find(|expectation| expectation.id == added.id).unwrap();
    assert_eq!((now.text.as_str(), now.source.clone()), ("Out.throughput_per_hour since start = 355/h ± 5%", None), "an empty field takes out what it had");
    assert_eq!(now.scenarios.iter().map(|inside| inside.scenario.as_str()).collect::<Vec<_>>(), all, "in the model's order");
    // A scenario's name and settings, an empty field taking its default.
    let with = |workspace: &Workspace| workspace.latest().scenarios.iter().find(|scenario| scenario.run.observations.is_some() || scenario.name != WITHOUT).unwrap().clone();
    let mut edit = ScenarioEdit::of(&with(&workspace), false);
    assert_eq!((edit.length.as_str(), edit.warm_up.as_str(), edit.observations.as_str()), ("8h", "", "3"));
    edit.name = "A normal day".to_string();
    edit.warm_up = "1h".to_string();
    edit.observations = "2".to_string();
    assert!(matches!(workspace.change_scenario(WITH, &edit, false), Err(Refusal::NotEditor(_))));
    workspace.change_scenario(WITH, &edit, true).unwrap();
    let status = workspace.status().unwrap();
    assert_eq!(status.scenario("A normal day").unwrap().settings.as_ref().unwrap().words(), "8 h after 1 h warm-up, average of 2 runs");
    assert!(status.expectations.iter().any(|line| line.id == added.id && line.inside("A normal day").is_some()), "what counts in it follows its name");
    let wrong = ScenarioEdit { length: "a while".to_string(), ..edit.clone() };
    assert!(matches!(workspace.change_scenario("A normal day", &wrong, true), Err(Refusal::Invalid(why)) if why.contains("`a while`")));
    workspace.set_scenario_runs("A normal day", 5, true).unwrap();
    assert_eq!(workspace.status().unwrap().scenario("A normal day").unwrap().settings.as_ref().unwrap().observations, 5);
    // One of the user's own, and gone again.
    let new = ScenarioEdit { name: "A bad month".to_string(), length: "20d".to_string(), ..ScenarioEdit::default() };
    workspace.add_scenario(&new, true).unwrap();
    assert_eq!(workspace.status().unwrap().scenarios.len(), 3);
    workspace.remove_scenario("A bad month", true).unwrap();
    assert_eq!(workspace.status().unwrap().scenarios.len(), 2);
    let Err(Refusal::Invalid(why)) = workspace.remove_scenario(WITHOUT, true) else { panic!("busy counts in it alone") };
    assert!(why.contains("busy"), "{why}");
    assert!(matches!(workspace.remove_line(&added.id, false), Err(Refusal::NotEditor(_))));
    workspace.remove_line(&added.id, true).unwrap();
    assert!(workspace.status().unwrap().expectations.iter().all(|expectation| expectation.id != added.id));
    // A line is checked as it is typed, by crabsim's own reader and against the model.
    assert_eq!(check_line("Press.working_share since start >= 60%", workspace.model()), Ok(()));
    let at = check_line("Press.working_share sinse start >= 60%", workspace.model()).unwrap_err();
    assert!(at.starts_with("At character 21"), "{at}");
    let unknown = check_line("Mill.working_share since start >= 60%", workspace.model()).unwrap_err();
    assert!(unknown.contains("Mill"), "{unknown}");
    // The window keeps each line's check until the model changes.
    let mut checks = LineChecks::default();
    let mut renamed = workspace.model().clone();
    renamed.instances[1].name = "Mill".to_string();
    assert!(checks.check("Mill.working_share since start >= 60%", workspace.model(), Some("before")).is_err());
    assert!(checks.check("Mill.working_share since start >= 60%", &renamed, Some("after")).is_ok(), "checked again against the model as it is now");
    let syntax = workspace.syntax().unwrap();
    assert!(syntax.len() == 2 && syntax[1].examples.iter().any(|(text, _)| text.contains("entering_mu")), "{syntax:#?}");
}

/// Every request can be removed from the record (spec issue 172, PR 4): the declined and
/// superseded ones all at once, and one that stands, whose lines become the user's own.
#[test]
fn requests_are_removed_and_the_lines_of_one_that_stands_become_the_users_own() {
    let folder = Folder::new("remove-requests");
    let agent = agent_on(&folder);
    let propose = |words: &str, id: &str, text: &str| {
        agent.call("add_request", json!({ "path": "line.json", "words": words, "drafts": [{ "id": id, "text": text, "scenarios": [WITHOUT] }] })).unwrap();
    };
    propose("ship", "out", "model.throughput_per_hour since start >= 300/h");
    propose("faster", "fast", "Out.mean_lead_time_s since start <= 1min");
    propose("never fail", "sound", "Press.failed_share since start <= 1%");
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    workspace.answer("r1", "accept", None).unwrap();
    workspace.answer("r2", "decline", Some("not now")).unwrap();
    workspace.answer("r3", "decline", Some("it never fails")).unwrap();
    let status = workspace.status().unwrap();
    let aside: Vec<String> = status.set_aside().iter().map(|request| request.id.clone()).collect();
    assert_eq!((aside.clone(), status.standing().len()), (vec!["r2".to_string(), "r3".to_string()], 1));
    workspace.remove_requests(&aside, false).unwrap();
    workspace.remove_requests(&["r1".to_string()], false).unwrap();
    let status = workspace.status().unwrap();
    assert!(status.requests.is_empty());
    assert_eq!(status.unrequested().iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["busy", "out"], "r1's line is the user's own now");
}

/// The next step worded for the user, with a button only when the move is the user's.
#[test]
fn the_next_step_is_worded_for_the_user_with_a_button_when_the_move_is_theirs() {
    let of = |step: serde_json::Value| Status::from_json(&json!({ "problems": 2, "next": "something else", "next_step": step }));
    let answer = of(json!({ "kind": "answer", "whose": "user", "requests": ["r24"] }));
    assert_eq!(answer.next_button(), Some(NextButton::Answer("r24".to_string())));
    assert!(answer.next_words().starts_with("Answer r24: accept"));
    let revise = of(json!({ "kind": "revise", "whose": "agent", "agent": "claude-code", "requests": ["r24"] }));
    assert_eq!((revise.next_words().as_str(), revise.next_button()), ("Waiting for claude-code to revise r24.", None));
    let check = of(json!({ "kind": "check", "whose": "anyone", "scenarios": ["A bad month"] }));
    assert_eq!((check.next_words().as_str(), check.next_button()), ("Run \"A bad month\": it hasn't run as it is now.", Some(NextButton::Run(vec!["A bad month".to_string()]))));
    assert_eq!(check.next_button().unwrap().label(), "Run \"A bad month\"");
    let several = of(json!({ "kind": "check", "whose": "anyone", "scenarios": ["A bad month", "With breakdowns"] }));
    assert_eq!((several.next_words().as_str(), several.next_button().unwrap().label().as_str()), ("Run \"A bad month\" and \"With breakdowns\": they haven't run as they are now.", "Run these 2"));
    let problems = of(json!({ "kind": "fix_problems", "whose": "anyone" }));
    assert_eq!((problems.next_words().as_str(), problems.next_button()), ("Fix the model's 2 problems: they stop it running.", Some(NextButton::ShowProblems)));
    let agree = |scenarios: serde_json::Value| Status::from_json(&json!({ "scenarios": scenarios, "next_step": { "kind": "agree", "whose": "anyone" } })).next_button().unwrap();
    let two = agree(json!([{ "name": "Without breakdowns" }, { "name": "With breakdowns" }]));
    assert_eq!(two, NextButton::AddLine(vec!["Without breakdowns".to_string(), "With breakdowns".to_string()]), "the user says in which");
    assert_eq!((two.label().as_str(), agree(json!([{ "name": "Peak" }])).label().as_str()), ("Add an expectation  \u{25be}", "Add an expectation"), "a menu only where there is a choice");
    let failing = of(json!({ "kind": "change_model", "whose": "anyone", "scenarios": ["With breakdowns"], "lines": ["busy", "out"] }));
    assert_eq!((failing.next_words().as_str(), failing.next_button()), ("Change the model until `busy` and `out` are met in \"With breakdowns\", or change them if they can't be.", None));
    let drafts = of(json!({ "kind": "drafts_cannot_be_met", "whose": "agent", "agent": "claude-code", "requests": ["r3"], "lines": ["fast"] }));
    assert_eq!(drafts.next_button(), None, "the agent revises it");
    let more = Status::from_json(&json!({ "scenarios": [{ "name": "With breakdowns", "verdict": "undecided", "current": true, "observations_needed": 40 }], "next_step": { "kind": "observe_more", "whose": "anyone", "scenarios": ["With breakdowns"], "lines": ["busy"] } }));
    assert_eq!(more.next_words(), "`busy` is undecided in \"With breakdowns\": about 40 runs in all would decide it.");
    assert_eq!(more.next_button().unwrap().label(), "Run it 40 times");
    let wrong = Status::from_json(&json!({ "scenarios": [{ "name": "A bad month", "problems": [{ "pointer": "/scenarios/0/changes/0", "message": "nothing is called `M99`" }] }], "next_step": { "kind": "fix_scenario", "whose": "anyone", "scenarios": ["A bad month"] } }));
    assert_eq!((wrong.next_words().as_str(), wrong.next_button()), ("\"A bad month\" can't run: Nothing is called `M99`. Correct its changed values, or change the model so they fit.", Some(NextButton::Correct("A bad month".to_string()))));
    assert_eq!(of(json!({ "kind": "a_kind_not_known_yet", "whose": "anyone" })).next_words(), "Something else", "crabsim's own sentence");
}

/// A check's finding, a gridlock, shows under its scenario and words the next step.
#[test]
fn a_gridlock_a_check_found_shows_under_its_scenario_and_words_the_next_step() {
    let status = Status::from_json(&json!({
        "next": "every expectation is met, but …",
        "next_step": { "kind": "gridlock", "whose": "anyone", "scenarios": ["With breakdowns"] },
        "scenarios": [{ "name": "With breakdowns", "findings": [{ "kind": "gridlock", "objects": ["Press A", "Press B"], "says": "gridlock: Press A > Press B > Press A each wait for the next for good" }] }, { "name": "Without breakdowns" }]
    }));

    let findings = &status.scenario(WITH).unwrap().findings;
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].objects, ["Press A", "Press B"]);
    assert!(findings[0].says.contains("Press A > Press B"));
    assert!(status.scenario(WITHOUT).unwrap().findings.is_empty());
    assert_eq!(
        status.next_words(),
        "Every expectation is met, but \"With breakdowns\" found `Press A`, `Press B` stuck for good, each waiting for the next. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to."
    );
    assert_eq!(status.next_button(), None);
}

/// A timer finding is labelled as one, and the gridlock's next step skips it when it comes first.
#[test]
fn a_timer_finding_is_labelled_as_one_and_no_gridlock() {
    let status = Status::from_json(&json!({
        "next": "every expectation is met, but …",
        "next_step": { "kind": "gridlock", "whose": "anyone", "scenarios": ["With breakdowns"] },
        "scenarios": [{ "name": "With breakdowns", "findings": [
            { "kind": "timer", "function": "lines.poll", "says": "timer: lines.poll was called back 86400 times" },
            { "kind": "gridlock", "objects": ["Press A", "Press B"], "says": "gridlock: Press A > Press B > Press A each wait for the next for good" }
        ] }]
    }));

    let findings = &status.scenario(WITH).unwrap().findings;
    assert_eq!((findings[0].label(), findings[0].is_gridlock(), findings[0].objects.len()), ("Timer:", false, 0));
    assert!(findings[0].hover().unwrap().contains("200"));
    assert_eq!(findings[1].label(), "Gridlock:");
    assert!(status.next_words().contains("`Press A`, `Press B` stuck for good"), "{}", status.next_words());
    let unknown = crabsim_window::status::FindingLine::from_json(&json!({ "kind": "later", "says": "something" }));
    assert_eq!((unknown.label(), unknown.hover()), ("Note:", None));
}

/// A scenario's expectations: not met first, then undecided, not checked and met,
/// a request's lines all met folded into one row, unfolding when one breaks, and a line's details.
#[test]
fn agreed_lines_list_what_is_not_met_first_and_fold_a_requests_lines_all_met() {
    let line = |id: &str, verdict: Option<&str>, request: Option<&str>| {
        let mut line = json!({ "id": id, "text": format!("{id}.working_share since start >= 1%"), "scenarios": [{ "scenario": WITHOUT, "current": true }] });
        if let Some(verdict) = verdict {
            line["scenarios"][0]["verdict"] = json!(verdict);
        }
        if let Some(request) = request {
            line["request"] = json!(request);
        }
        line
    };
    let mut lines = vec![line("a", Some("met"), Some("r8")), line("b", Some("not_met"), Some("r2")), line("c", Some("met"), Some("r8")), line("d", None, None), line("e", Some("met"), Some("r8")), line("f", Some("undecided"), Some("r2"))];
    lines.push(json!({ "id": "g", "text": "x", "scenarios": [{ "scenario": WITH, "verdict": "met", "current": true }] }));
    let status = Status::from_json(&json!({ "expectations": lines }));
    let ids = |rows: &[Row]| -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Line(line, _) => line.id.clone(),
                Row::More { request, more } => format!("{more} more of {request}"),
            })
            .collect()
    };
    let none = std::collections::HashSet::new();
    assert_eq!(ids(&status.rows_of(WITHOUT, &none)), ["b", "f", "d", "a", "2 more of r8"]);
    let unfolded: std::collections::HashSet<String> = ["r8".to_string()].into();
    assert_eq!(ids(&status.rows_of(WITHOUT, &unfolded)), ["b", "f", "d", "a", "c", "e"]);
    assert_eq!(ids(&status.rows_of(WITH, &none)), ["g"]);
    // One of r8's breaks: its lines unfold.
    let mut broken = status.clone();
    broken.expectations[2].scenarios[0].verdict = Some("not_met".to_string());
    assert_eq!(ids(&broken.rows_of(WITHOUT, &none)), ["b", "c", "f", "d", "a", "e"]);
    // A line's details.
    let detailed = Status::from_json(&json!({ "expectations": [{
        "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "source": "the MES", "band": ["342/h", "378/h"],
        "scenarios": [{ "scenario": WITH, "verdict": "met", "current": true, "run": "run-7", "ci95": ["355/h", "361/h"] }, { "scenario": "A bad month", "current": false }]
    }] }));
    let settings = CheckSettings { length: "1d 00:00:00".to_string(), warm_up: "02:00:00".to_string(), observations: 10 };
    assert_eq!(settings.words(), "1 day after 2 h warm-up, average of 10 runs");
    let rate = &detailed.expectations[0];
    let details = rate.details(rate.inside(WITH).unwrap(), Some("2026-12-01T10:00:00Z"));
    assert_eq!(
        details,
        [
            "Counts in \"A bad month\" too",
            "Source: the MES",
            "Judged by run-7, ended 2026-12-01 10:00 UTC: met",
            "95% interval 355/h to 361/h, against the band 342/h to 378/h"
        ]
    );
    // An object's name in a line is a link.
    let names = ["Press".to_string(), "Press 2".to_string(), "Out".to_string()];
    let parts = line_parts("every Press 2.working_share since start >= Press.working_share", &names);
    let linked: Vec<_> = parts.iter().filter_map(|(_, name)| name.clone()).collect();
    assert_eq!(linked, ["Press 2", "Press"]);
    assert_eq!(parts.iter().map(|(text, _)| text.as_str()).collect::<String>(), "every Press 2.working_share since start >= Press.working_share");
    assert!(line_parts("Pressure.mus now = 1", &names).iter().all(|(_, name)| name.is_none()), "only whole names");
}

/// The header counts what is met and says in what the rest stands (drawing 1 of the second round).
#[test]
fn the_header_says_how_many_scenarios_are_met_and_how_the_rest_stand() {
    let line = json!([{ "id": "e", "text": "x", "scenarios": (["a", "b", "c", "d", "e"].map(|name| json!({ "scenario": name }))) }]);
    let status = Status::from_json(&json!({ "summary": "1 of 5 scenarios met", "expectations": line, "scenarios": [
        { "name": "a", "verdict": "met", "current": true, "run": "run-1" },
        { "name": "b", "verdict": "not_met", "current": true, "run": "run-2" },
        { "name": "c", "current": false },
        { "name": "d", "verdict": "met", "current": false, "run": "run-3", "summary": "met by run-3, not run since change 4" },
        { "name": "e", "current": false },
        { "name": "f", "current": false }
    ] }));
    let words: Vec<(String, Tone)> = status.headline(&Rules::default());
    assert_eq!(
        words,
        [("1 of 5 scenarios met", Tone::Met), ("1 not met", Tone::Bad), ("2 not run yet", Tone::Note), ("1 not run since a change", Tone::Note)].map(|(words, tone)| (words.to_string(), tone))
    );
    let verdict = |name: &str| status.scenario(name).unwrap().verdict_text().0;
    assert_eq!([verdict("c"), verdict("d"), verdict("f")], ["not run yet", "met before a change", "no expectations yet"]);
    assert_eq!(status.scenario("d").unwrap().since().unwrap(), "Met by run-3, not run since change 4. Run it to judge it as it is now");
    assert_eq!(status.scenario("a").unwrap().since(), None);
    assert_eq!(status.runnable(), ["a", "b", "c", "d", "e"], "nothing counts in f");
}

/// "Too close to tell yet" with the runs that would decide it, unless no number of them would.
#[test]
fn an_undecided_scenario_says_how_many_runs_would_decide_it() {
    let of = |needed: serde_json::Value, current: bool| Status::from_json(&json!({ "scenarios": [{ "name": "a", "verdict": "undecided", "current": current, "run": "run-1", "observations_needed": needed }] })).scenarios[0].to_decide();
    assert_eq!(of(json!(40), true), Some(ToDecide::Runs(40)));
    assert_eq!(of(json!(2_000_000), true), Some(ToDecide::TooClose), "more than a scenario can have");
    assert_eq!(of(json!(null), true), Some(ToDecide::Varies));
    assert_eq!(of(json!(40), false), None, "it is run again as it is now first");
}

/// Issue 381: what a press said about a check stayed after the model changed.
#[test]
fn what_a_press_on_run_said_goes_once_the_scenario_changed() {
    let status = |running: &[&str], current: bool| Status::from_json(&json!({ "scenarios": [{ "name": "a", "running": running, "current": current }, { "name": "b", "current": true }] }));
    let given = |started: &[&str]| RunGiven { runs: vec![("a".to_string(), "run-2".to_string()), ("b".to_string(), "run-3".to_string())], started: started.iter().map(|name| name.to_string()).collect() };
    let mut tab = StatusTab::new();
    // Started by the press, or joined while it ran: its block says that it runs.
    tab.run_given(&given(&["a", "b"]), Some(&status(&["run-2"], false)));
    assert_eq!(tab.note(), None);
    tab.run_given(&given(&[]), Some(&status(&["run-2"], false)));
    assert_eq!(tab.note(), Some("\"b\" was run already as it is, by run-3"));
    // Already done: it says so until one of them changes.
    tab.run_given(&given(&[]), Some(&status(&[], true)));
    for _ in 0..2 {
        tab.follow_check(&status(&[], true));
        assert_eq!(tab.note(), Some("\"a\" and \"b\" were run already as they are, by run-2 and run-3"));
    }
    tab.follow_check(&status(&[], false));
    assert_eq!(tab.note(), None);
    // What another action said since stays.
    tab.run_given(&given(&[]), Some(&status(&[], true)));
    tab.say("Added your expectation: it is agreed".to_string());
    tab.follow_check(&status(&[], false));
    assert_eq!(tab.note(), Some("Added your expectation: it is agreed"));
}

/// An agent proposes a scenario with an expectation that counts in it: the card says what it is,
/// and the user can take it out or accept it.
#[test]
fn a_request_shows_the_scenarios_it_proposes_and_removes() {
    let folder = Folder::new("proposed");
    let agent = agent_on(&folder);
    let bad = json!({ "name": "A bad month", "length": "20d", "observations": 20, "changes": [{ "classes": ["Station"], "attribute": "process_time", "value": "+10%" }] });
    agent
        .call("add_request", json!({ "path": "line.json", "words": "what if the press slows down?", "scenarios": [bad, { "removes": WITH }], "drafts": [{ "id": "slow", "text": "Press.working_share since start <= 95%", "scenarios": ["A bad month"] }] }))
        .unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let r1 = workspace.status().unwrap().requests[0].clone();
    let proposed = &r1.scenarios[0];
    assert_eq!((proposed.title().as_str(), proposed.conditions.as_str()), ("New scenario \"A bad month\"", "20 days, average of 20 runs"));
    assert_eq!(proposed.changes.len(), 1, "{proposed:?}");
    assert!(proposed.changes[0].contains("Station") && proposed.changes[0].contains("+10%"), "{proposed:?}");
    assert_eq!(r1.removes_scenarios, [WITH]);
    assert!(r1.drafts[0].inside("A bad month").unwrap().proposed);
    workspace.remove_scenario_draft("r1", WITH).unwrap();
    assert!(workspace.status().unwrap().requests[0].removes_scenarios.is_empty());
    workspace.answer("r1", "accept", None).unwrap();
    let status = workspace.status().unwrap();
    assert_eq!(status.scenarios.iter().map(|scenario| scenario.name.as_str()).collect::<Vec<_>>(), [WITHOUT, WITH, "A bad month"]);
    assert_eq!(status.runnable(), [WITHOUT, "A bad month"]);
}

/// What is typed in the tab follows the scenario it is typed in.
#[test]
fn what_is_typed_in_a_block_follows_its_scenario() {
    let mut tab = StatusTab::new();
    tab.want_line("a");
    assert!(tab.take_line_wish());
    tab.new_line.as_mut().unwrap().text = "Out.mus_in since start >= 1".to_string();
    // Add an expectation in another block takes what was typed there with it.
    tab.want_line("b");
    let line = tab.new_line.clone().unwrap();
    assert_eq!((line.within.as_str(), line.scenarios.clone(), line.text.as_str()), ("b", vec!["a".to_string(), "b".to_string()], "Out.mus_in since start >= 1"));
    tab.tables.insert("b".to_string(), Default::default());
    tab.folded.insert("b".to_string());
    let edit = ScenarioEdit { name: "c ".to_string(), ..ScenarioEdit::default() };
    tab.done(&StatusAction::ChangeScenario { name: "b".to_string(), edit });
    assert!(tab.tables.contains_key("c") && tab.folded.contains("c"));
    let line = tab.new_line.clone().unwrap();
    assert_eq!((line.within.as_str(), line.scenarios), ("c", vec!["a".to_string(), "c".to_string()]));
    tab.done(&StatusAction::RemoveScenario("c".to_string()));
    assert!(tab.tables.is_empty() && tab.new_line.is_none());
    // A badge's click opens its line in its scenario, unfolded, and scrolls to it once.
    tab.folded.insert("a".to_string());
    tab.open_at_line("e1", Some("a"));
    let key = line_key("e1", "a");
    assert!(!tab.folded.contains("a") && tab.is_unfolded(&key));
    assert!(!tab.take_scroll("r1") && tab.take_scroll(&key) && !tab.take_scroll(&key));
}

/// A Source whose orders wait leaves the mix open for its orders, not for making MUs as fast as they
/// leave, and is named once though it makes several classes.
#[test]
fn a_mix_left_open_by_orders_says_so() {
    let source = |name: &str, class: &str, reach: &str| json!({ "source": name, "mu_class": class, "reach": reach, "per_hour": null });
    let words = |sources: Vec<serde_json::Value>, open: serde_json::Value| mix_words(&json!({ "to": "Press", "settled": false, "sources": sources, "open_orders": open }), "none");
    let by_orders = "off an order list whose orders wait for a Start, or that has none yet";
    assert_eq!(words(vec![source("In", "Frame", "always"), source("In", "Door", "always")], json!(["In"])), [format!("Only a run tells the whole mix: In works {by_orders}")]);
    assert_eq!(words(vec![source("In", "Frame", "always")], json!(["In", "Gate"])), [format!("Only a run tells the whole mix: In, Gate work {by_orders}")]);
    assert_eq!(
        words(vec![source("In", "Frame", "always"), source("Endless", "MU", "always"), source("Gate", "Frame", "sometimes"), source("Gate", "Door", "sometimes")], json!(["In"])),
        ["Only a run tells the whole mix: Endless, Gate send MUs elsewhere too, or as fast as they leave".to_string(), format!("Only a run tells the whole mix: In works {by_orders}")]
    );
}
