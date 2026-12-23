//! The Status window's logic (ADR 0030, spec issue 172, PR 4): where the open model stands,
//! opening a model verifying it, the user answering an agent's requests while the agent holds the
//! file, changing and removing drafts past its claim, the user's own lines, stage settings, removing
//! requests, and the next step and agreed lines as the window words and groups them. An agent is
//! played by a catalogue opened as `Source::Mcp`. No window.

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_ui::status::{check_line, line_parts, CheckGiven, CheckSettings, LineChecks, LineEdit, NextButton, Row, SettingsEdit, Status, StatusTab};
use crabsim_ui::workspace::{DraftRefusal, Refusal, Workspace};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Source every 10 s and a Press of 8 s, working 80% of the time.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Press","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Press","exit":1,"entrance":1},
  {"from":"Press","to":"Out","exit":1,"entrance":1}],
  "expectations":[{"id":"busy","text":"Press.working_share since start >= 70%"}]}"#;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-status-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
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
fn opening_a_model_verifies_it_and_the_status_says_where_it_stands() {
    let folder = Folder::new("open");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let status = workspace.status().unwrap();
    assert_eq!(status.stage, "verified", "{status:#?}");
    assert!(status.verification.current);
    let busy = &status.expectations[0];
    assert_eq!((busy.verdict.as_deref(), busy.verdict_text().as_str()), (Some("met"), "met"));
    assert!(status.next.starts_with("validate `line.json`"), "{}", status.next);
    // Opened again as it is, it isn't checked again.
    assert!(workspace.open_model("line.json"));
    assert!(!workspace.status().unwrap().checking());
    let given = workspace.check_stage("verification").unwrap();
    assert_eq!(given, CheckGiven { runs: vec!["run-1".to_string()], started: false }, "the same check");
    // Verify pressed again says so, rather than that it is checking (issue 381).
    let mut tab = StatusTab::new();
    tab.check_given("verification", given);
    tab.follow_check(&status);
    assert_eq!(tab.note(), Some("Verification was checked by run-1 already, and nothing has changed since"));
}

#[test]
fn the_user_answers_what_an_agent_proposed_while_it_holds_the_file() {
    let folder = Folder::new("answer");
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "proposing" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "words": "ship 300 an hour", "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h" }] })).unwrap();
    agent
        .call("add_request", json!({ "path": "line.json", "reason": "the press could wear", "drafts": [{ "id": "wear", "text": "Press.failed_share since start <= 5%" }, { "removes": "busy" }] }))
        .unwrap();
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let status = workspace.status().unwrap();
    assert_eq!(status.to_answer(), ["r1", "r2"]);
    assert_eq!(status.requests[0].origin(), "\"ship 300 an hour\"");
    assert_eq!(status.requests[1].origin(), "test-harness's own suggestion: the press could wear");
    assert_eq!((status.requests[1].removes.clone(), status.requests[0].state_text()), (vec!["busy".to_string()], "waiting for your answer".to_string()));
    assert_eq!(status.requests[0].drafts[0].verdict.as_deref(), Some("met"), "opening it verified the drafts too");
    assert_eq!(status.unrequested().iter().map(|expectation| expectation.id.as_str()).collect::<Vec<_>>(), ["busy"], "the user's own");
    // Accepting isn't a change to the model: the check stays current.
    workspace.answer("r1", "accept", None).unwrap();
    let status = workspace.status().unwrap();
    assert!(status.verification.current && status.stage == "verified", "{status:#?}");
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
    // Validation has nothing to check.
    assert!(!status.has_stage("validation"));
    assert!(workspace.check_stage("validation").unwrap_err().contains("no validation expectations"));
}

#[test]
fn an_expectation_the_model_cant_meet_says_why_before_anything_runs() {
    let folder = Folder::new("bounds");
    let user = Catalogue::open(Settings::new(&folder.0, Source::Cli)).unwrap();
    let fast = LINE.replace(r#""id":"busy","text":"Press.working_share since start >= 70%""#, r#""id":"fast","text":"Out.throughput_per_hour since start >= 400/h""#);
    user.call("write_model", json!({ "path": "fast.json", "text": fast })).unwrap();
    drop(user);
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("fast.json"));
    let status = workspace.status().unwrap();
    let why = status.expectations[0].cannot_be_met.as_deref().expect("a bound");
    assert!(why.contains("360/h"), "{why}");
    assert!(status.next.starts_with("crabsim works out that fast can't be met as the model is"), "{}", status.next);
}

/// An agent's catalogue on the folder, claiming `line.json`.
fn agent_on(folder: &Folder) -> Catalogue {
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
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
        .call("add_request", json!({ "path": "line.json", "words": "ship 300 an hour", "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h" }, { "id": "wear", "text": "Press.failed_share since start <= 5%" }] }))
        .unwrap();
    let mut workspace = Workspace::open(&folder.0);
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

/// The user's own lines and a stage's settings change from the Status window, asking for a
/// take-over while an agent holds the model, as every other change of the user's does.
#[test]
fn the_users_own_lines_and_stage_settings_change_past_an_agent_only_as_a_take_over() {
    let folder = Folder::new("own-lines");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    let mut line = LineEdit::new();
    line.text = "Out.throughput_per_hour since start = 360/h ± 5%".to_string();
    line.stage = "validation".to_string();
    line.source = "the MES".to_string();
    line.observations = "3".to_string();
    workspace.add_line(&line, false).unwrap();
    let status = workspace.status().unwrap();
    let added = status.expectations.iter().find(|expectation| expectation.stage == "validation").expect("added").clone();
    assert_eq!((added.request.clone(), added.source.as_deref(), added.settings.as_ref().map(|own| own.observations)), (None, Some("the MES"), Some(3)), "{added:#?}");
    // An agent claims the model: each change asks for a take-over, which then goes through.
    let _agent = agent_on(&folder);
    let mut changed = LineEdit::of(&added, &status.validation.settings);
    changed.text = "Out.throughput_per_hour since start = 355/h ± 5%".to_string();
    changed.observations.clear();
    assert!(matches!(workspace.change_line(&added.id, &changed, false), Err(Refusal::NotEditor(_))));
    workspace.change_line(&added.id, &changed, true).unwrap();
    let status = workspace.status().unwrap();
    let now = status.expectations.iter().find(|expectation| expectation.id == added.id).unwrap();
    assert_eq!((now.text.as_str(), now.settings.clone()), ("Out.throughput_per_hour since start = 355/h ± 5%", None), "an empty field takes out what it had");
    let settings = SettingsEdit { length: "8h".to_string(), warm_up: "1h".to_string(), observations: "2".to_string() };
    assert!(matches!(workspace.set_stage_settings("verification", &settings, false), Err(Refusal::NotEditor(_))));
    workspace.set_stage_settings("verification", &settings, true).unwrap();
    assert_eq!(workspace.status().unwrap().verification.settings.words(), "8 h after a 1 h warm-up, 2 observations");
    let wrong = SettingsEdit { length: "a while".to_string(), ..settings.clone() };
    assert!(matches!(workspace.set_stage_settings("verification", &wrong, true), Err(Refusal::Invalid(why)) if why.contains("`a while`")));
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
        agent.call("add_request", json!({ "path": "line.json", "words": words, "drafts": [{ "id": id, "text": text }] })).unwrap();
    };
    propose("ship", "out", "model.throughput_per_hour since start >= 300/h");
    propose("faster", "fast", "Out.mean_lead_time_s since start <= 1min");
    propose("never fail", "sound", "Press.failed_share since start <= 1%");
    agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    let mut workspace = Workspace::open(&folder.0);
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
    assert_eq!(of(json!({ "kind": "check", "whose": "anyone", "stage": "validation" })).next_button(), Some(NextButton::Validate));
    assert_eq!(of(json!({ "kind": "check", "whose": "anyone", "stage": "verification" })).next_button(), Some(NextButton::Verify));
    let problems = of(json!({ "kind": "fix_problems", "whose": "anyone" }));
    assert_eq!((problems.next_words().as_str(), problems.next_button()), ("Fix the model's 2 problems: they stop it running.", Some(NextButton::ShowProblems)));
    assert_eq!(of(json!({ "kind": "agree", "whose": "anyone" })).next_button(), Some(NextButton::AddLine));
    let failing = of(json!({ "kind": "change_model", "whose": "anyone", "stage": "verification", "lines": ["busy", "out"] }));
    assert_eq!((failing.next_words().as_str(), failing.next_button()), ("Change the model until `busy` and `out` are met, or change them if they can't be.", None));
    let drafts = of(json!({ "kind": "drafts_cannot_be_met", "whose": "agent", "agent": "claude-code", "requests": ["r3"], "lines": ["fast"] }));
    assert_eq!(drafts.next_button(), None, "the agent revises it");
    assert_eq!(of(json!({ "kind": "a_kind_not_known_yet", "whose": "anyone" })).next_words(), "Something else", "crabsim's own sentence");
}

/// A check's finding, a gridlock, shows under its stage and words the next step.
#[test]
fn a_gridlock_a_check_found_shows_under_its_stage_and_words_the_next_step() {
    let status = Status::from_json(&json!({
        "next": "every verification line is met, but …",
        "next_step": { "kind": "gridlock", "whose": "anyone", "stage": "verification" },
        "verification": { "passed": true, "findings": [{ "kind": "gridlock", "objects": ["Press A", "Press B"], "says": "gridlock: Press A > Press B > Press A each wait for the next for good" }] }
    }));

    let findings = &status.check_of("verification").findings;
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].objects, ["Press A", "Press B"]);
    assert!(findings[0].says.contains("Press A > Press B"));
    assert!(status.check_of("validation").findings.is_empty());
    assert_eq!(
        status.next_words(),
        "Every verification line is met, but its check found `Press A`, `Press B` stuck for good, each waiting for the next. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to."
    );
    assert_eq!(status.next_button(), None);
}

/// A timer finding is labelled as one, and the gridlock's next step skips it when it comes first.
#[test]
fn a_timer_finding_is_labelled_as_one_and_no_gridlock() {
    let status = Status::from_json(&json!({
        "next": "every verification line is met, but …",
        "next_step": { "kind": "gridlock", "whose": "anyone", "stage": "verification" },
        "verification": { "passed": true, "findings": [
            { "kind": "timer", "function": "lines.poll", "says": "timer: lines.poll was called back 86400 times" },
            { "kind": "gridlock", "objects": ["Press A", "Press B"], "says": "gridlock: Press A > Press B > Press A each wait for the next for good" }
        ] }
    }));

    let findings = &status.check_of("verification").findings;
    assert_eq!((findings[0].label(), findings[0].is_gridlock(), findings[0].objects.len()), ("Timer:", false, 0));
    assert!(findings[0].hover().unwrap().contains("200"));
    assert_eq!(findings[1].label(), "Gridlock:");
    assert!(status.next_words().contains("`Press A`, `Press B` stuck for good"), "{}", status.next_words());
    let unknown = crabsim_ui::status::FindingLine::from_json(&json!({ "kind": "later", "says": "something" }));
    assert_eq!((unknown.label(), unknown.hover()), ("Note:", None));
}

/// What the model must do, grouped by stage: not met first, then undecided, not checked and met,
/// a request's lines all met folded into one row, unfolding when one breaks, and a line's details.
#[test]
fn agreed_lines_list_what_is_not_met_first_and_fold_a_requests_lines_all_met() {
    let line = |id: &str, verdict: Option<&str>, request: Option<&str>| {
        let mut line = json!({ "id": id, "text": format!("{id}.working_share since start >= 1%"), "stage": "verification", "current": true });
        if let Some(verdict) = verdict {
            line["verdict"] = json!(verdict);
        }
        if let Some(request) = request {
            line["request"] = json!(request);
        }
        line
    };
    let mut lines = vec![line("a", Some("met"), Some("r8")), line("b", Some("not_met"), Some("r2")), line("c", Some("met"), Some("r8")), line("d", None, None), line("e", Some("met"), Some("r8")), line("f", Some("undecided"), Some("r2"))];
    lines.push(json!({ "id": "g", "text": "x", "stage": "validation", "verdict": "met", "current": true }));
    let status = Status::from_json(&json!({ "expectations": lines }));
    let ids = |rows: &[Row]| -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Line(line) => line.id.clone(),
                Row::More { request, more } => format!("{more} more of {request}"),
            })
            .collect()
    };
    let none = std::collections::HashSet::new();
    assert_eq!(ids(&status.stage_rows("verification", &none)), ["b", "f", "d", "a", "2 more of r8"]);
    let unfolded: std::collections::HashSet<String> = ["r8".to_string()].into();
    assert_eq!(ids(&status.stage_rows("verification", &unfolded)), ["b", "f", "d", "a", "c", "e"]);
    assert_eq!(ids(&status.stage_rows("validation", &none)), ["g"]);
    // One of r8's breaks: its lines unfold.
    let mut broken = status.clone();
    broken.expectations[2].verdict = Some("not_met".to_string());
    assert_eq!(ids(&broken.stage_rows("verification", &none)), ["b", "c", "f", "d", "a", "e"]);
    // A line's details.
    let detailed = Status::from_json(&json!({ "expectations": [{
        "id": "rate", "text": "Out.throughput_per_hour since start = 360/h ± 5%", "stage": "validation", "verdict": "met", "current": true,
        "source": "the MES", "run": "run-7", "ci95": ["355/h", "361/h"], "band": ["342/h", "378/h"]
    }] }));
    let stage = CheckSettings { length: "1d 00:00:00".to_string(), warm_up: "02:00:00".to_string(), observations: 10 };
    assert_eq!(stage.words(), "a day after a 2 h warm-up, 10 observations");
    let details = detailed.expectations[0].details(&stage, Some("2026-12-01T10:00:00Z"));
    assert_eq!(
        details,
        [
            "Its check runs over a day after a 2 h warm-up, 10 observations, as its stage's do",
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

/// A status with validation lines of these settings, each a length in days and observations, or
/// none for the stage's.
fn validation_of(lines: &[Option<(u32, u32)>]) -> Status {
    let settings = |(days, observations): (u32, u32)| json!({ "length": format!("{days}d 00:00:00"), "warm_up": "00:00:00", "observations": observations });
    let lines: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(index, own)| {
            let mut line = json!({ "id": format!("e{index}"), "text": "Out.throughput_per_hour since start >= 48/h", "stage": "validation" });
            if let Some(own) = own {
                line["settings"] = settings(*own);
            }
            line
        })
        .collect();
    Status::from_json(&json!({ "validation": { "settings": settings((1, 10)) }, "expectations": lines }))
}

/// Issue 384: the user tests' seat line said "a day, 10 observations" though both its lines are
/// checked over 20 days with 20 observations.
#[test]
fn a_stage_says_what_its_checks_run_over_not_only_its_own_settings() {
    let over = |lines: &[Option<(u32, u32)>]| validation_of(lines).checks_over("validation");
    assert_eq!(over(&[]), "a day, 10 observations");
    assert_eq!(over(&[None, None]), "a day, 10 observations");
    assert_eq!(over(&[Some((1, 10)), None]), "a day, 10 observations", "its own, but the same");
    assert_eq!(over(&[Some((20, 20))]), "20 days, 20 observations, set by its line");
    assert_eq!(over(&[Some((20, 20)), Some((20, 20))]), "20 days, 20 observations, set by its lines");
    assert_eq!(over(&[Some((20, 20)), Some((5, 20))]), "each line by settings of its own");
    assert_eq!(over(&[Some((20, 20)), None]), "a day, 10 observations, and 1 line by settings of its own");
    assert_eq!(over(&[Some((20, 20)), None, Some((5, 20))]), "a day, 10 observations, and 2 lines by settings of their own");
    assert!(validation_of(&[Some((20, 20))]).all_have_settings("validation"));
    assert!(!validation_of(&[Some((20, 20)), None]).all_have_settings("validation"));
    assert!(!validation_of(&[]).all_have_settings("validation"));
    // A waiting request's drafts are checked too.
    let drafted = Status::from_json(&json!({
        "validation": { "settings": { "length": "1d 00:00:00", "warm_up": "00:00:00", "observations": 10 } },
        "requests": [{ "id": "r1", "state": "waiting", "drafts": [
            { "id": "out", "text": "Out.throughput_per_hour since start >= 48/h", "stage": "validation", "settings": { "length": "20d 00:00:00", "warm_up": "00:00:00", "observations": 20 } }
        ] }]
    }));
    assert_eq!(drafted.checks_over("validation"), "20 days, 20 observations, set by its line");
}

/// Issue 381: "Checking validation with run-2" stayed after run-2 had ended.
#[test]
fn what_a_press_on_validate_said_goes_once_the_check_has_ended() {
    let status = |running: &[&str], current: bool| Status::from_json(&json!({ "validation": { "running": running, "current": current } }));
    let given = |started| CheckGiven { runs: vec!["run-2".to_string(), "run-3".to_string()], started };
    // Started by the press, or joined while it was going already.
    for started in [true, false] {
        let mut tab = StatusTab::new();
        tab.check_given("validation", given(started));
        assert_eq!(tab.note(), Some("Checking validation with run-2, run-3"));
        for running in [&["run-2", "run-3"][..], &["run-3"]] {
            tab.follow_check(&status(running, false));
            assert_eq!(tab.note(), Some("Checking validation with run-2, run-3"));
        }
        tab.follow_check(&status(&[], true));
        assert_eq!(tab.note(), None, "started by the press: {started}");
    }
    // Already done: it says so until the model changes.
    let mut tab = StatusTab::new();
    tab.check_given("validation", given(false));
    for _ in 0..2 {
        tab.follow_check(&status(&[], true));
        assert_eq!(tab.note(), Some("Validation was checked by run-2, run-3 already, and nothing has changed since"));
    }
    tab.follow_check(&status(&[], false));
    assert_eq!(tab.note(), None);
    // What another action said since stays.
    tab.check_given("validation", given(true));
    tab.say("Added your line: it is agreed".to_string());
    tab.follow_check(&status(&[], true));
    assert_eq!(tab.note(), Some("Added your line: it is agreed"));
}
