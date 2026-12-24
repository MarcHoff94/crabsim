//! Agreeing (ADR 0030, amended on 2026-11-28 after two agent trials), through `call(name, JSON)`:
//! an agent proposes only through requests with draft lines, the user answers a whole request,
//! accepting it, asking for changes or declining it, only the agent that wrote a request revises
//! it, and no operation lets an agent change what the user agreed or said.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, ErrorKind, OperationError, Settings, Source};
use serde_json::{json, Value};

/// Source every 10 s, Press A 8 s, so it works 80% of the time, then a Drain.
const LINE: &str = r#"{"format_version":3,"classes":[{"name":"Press","parent":"Station"}],"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Press","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

struct Both {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Both {
    fn new(name: &str) -> Both {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = Both::agent_named(&folder, "test-harness");
        agent.call("claim_model", json!({ "path": "line.json", "goal": "agree what the line must do", "doing": "proposing" })).unwrap();
        Both { folder, user, agent }
    }

    fn agent_named(folder: &TempFolder, name: &str) -> Catalogue {
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.set_client_name(name);
        agent
    }

    fn edit(catalogue: &Catalogue, changes: Value) -> Result<Value, OperationError> {
        common::edit(catalogue, json!({ "path": "line.json", "changes": changes }))
    }

    /// The agent's change, which must go through, reading the model first if someone changed it.
    fn agent_edits(&self, changes: Value) -> Value {
        Both::edit(&self.agent, changes).unwrap_or_else(|error| panic!("{error}"))
    }

    /// The user's change, past the agent's claim.
    fn user_edits(&self, changes: Value) -> Value {
        self.user.set_take_over(true);
        let edited = Both::edit(&self.user, changes).unwrap_or_else(|error| panic!("{error}"));
        self.user.set_take_over(false);
        edited
    }

    fn answer(&self, request: &str, answer: &str, comment: Option<&str>) -> Result<Value, OperationError> {
        let mut input = json!({ "path": "line.json", "request": request, "answer": answer });
        if let Some(comment) = comment {
            input["comment"] = json!(comment);
        }
        let answered = self.user.call("answer_request", input);
        if let Ok(output) = &answered {
            common::assert_fits_its_schema(&self.user, "answer_request", output);
        }
        answered
    }

    fn status(&self, catalogue: &Catalogue) -> Value {
        let status = catalogue.call("get_status", json!({ "path": "line.json", "full": true })).unwrap();
        common::assert_fits_its_schema(catalogue, "get_status", &status);
        status
    }

    fn model(&self) -> crabsim_model::Model {
        crabsim_model::load(&self.folder.read("line.json")).unwrap()
    }

    /// The agent proposes `r1`: the user's words, two drafts.
    fn propose(&self) {
        self.agent_edits(json!([{ "change": "add_request", "words": "keep the press busy", "restatement": "Press A works at least 70% of the time, and the line ships 300 an hour", "drafts": [
            { "text": "Press A.working_share since start >= 70%" },
            { "id": "out", "text": "model.throughput_per_hour since start >= 300/h" }
        ] }]));
    }
}

fn request<'s>(status: &'s Value, id: &str) -> &'s Value {
    status["requests"].as_array().unwrap().iter().find(|request| request["id"] == id).unwrap_or_else(|| panic!("no {id} in {status:#}"))
}

#[test]
fn an_agent_proposes_only_through_a_request_with_drafts() {
    let both = Both::new("agreeing-propose");
    // An agent writes no agreed line itself, and the old ways to agree are gone.
    for change in [
        json!({ "change": "add_expectation", "text": "Press A.working_share since start >= 70%" }),
        json!({ "change": "set_expectation", "id": "e1", "text": "Press A.working_share since start >= 10%" }),
        json!({ "change": "remove_expectation", "id": "e1" }),
    ] {
        let refused = Both::edit(&both.agent, json!([change])).unwrap_err();
        assert_eq!(refused.kind, ErrorKind::NotAllowed, "{refused}");
        assert!(refused.message.contains("profile names it") && refused.message.contains("add_request"), "{refused}");
    }
    for gone in ["question_expectation", "accept_expectation", "accept_request"] {
        let refused = Both::edit(&both.agent, json!([{ "change": gone, "id": "e1" }])).unwrap_err();
        assert_eq!(refused.kind, ErrorKind::InvalidInput, "{gone}: {refused}");
    }
    let refused = Both::edit(&both.agent, json!([{ "change": "add_request", "restatement": "something", "drafts": [] }])).unwrap_err();
    assert!(refused.message.contains("`words`") && refused.message.contains("`reason`"), "{refused}");
    both.propose();
    let model = both.model();
    assert!(model.expectations.is_empty(), "nothing is agreed yet");
    let r1 = &model.requests[0];
    assert_eq!((r1.id.as_str(), r1.agent.as_deref(), r1.state), ("r1", Some("test-harness"), crabsim_model::RequestState::Waiting));
    assert_eq!(r1.lines().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["e1", "out"], "a free id for the one without");
    let status = both.status(&both.agent);
    let r1 = request(&status, "r1");
    assert_eq!((r1["state"].clone(), r1["waiting_for"].clone()), (json!("waiting"), json!("user")));
    assert_eq!(r1["drafts"].as_array().unwrap().len(), 2);
    assert!(status["next"].as_str().unwrap().starts_with("ask the user to answer r1"), "{status:#}");
    // The agent's own suggestion has its reason instead of the user's words, and may only
    // replace or remove what is agreed.
    // A draft removing what isn't agreed is saved, as any change of an agent's is (spec issue 353,
    // PR E4), and is the model's problem until the request goes.
    let saved = Both::edit(&both.agent, json!([{ "change": "add_request", "reason": "300 leaves room for failures", "drafts": [{ "removes": "out" }] }])).unwrap();
    assert_eq!((saved["valid"].clone(), saved["problems"].clone()), (json!(false), json!(1)), "{saved}");
    let problems = both.agent.call("validate_model", json!({ "path": "line.json" })).unwrap()["problems"].clone();
    assert!(problems.as_array().unwrap().iter().any(|problem| problem["pointer"] == "/requests/1/drafts/0/removes" && problem["message"].as_str().unwrap().contains("no agreed line `out`: nothing is agreed yet")), "{problems:#}");
    both.agent.call("withdraw_request", json!({ "path": "line.json", "id": "r2" })).unwrap();
    both.agent_edits(json!([{ "change": "add_request", "reason": "the Source sends 360 an hour", "drafts": [{ "text": "In.mus_out since start >= 8000" }] }]));
    assert_eq!(both.model().requests[1].reason.as_deref(), Some("the Source sends 360 an hour"));
}

#[test]
fn the_user_alone_answers_and_accepting_makes_the_drafts_agreed() {
    let both = Both::new("agreeing-accept");
    both.propose();
    let refused = both.agent.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap_err();
    assert!(refused.message.contains("only for the user"), "{refused}");
    assert!(both.answer("r1", "ask_for_changes", None).unwrap_err().message.contains("what you want changed"));
    assert!(both.answer("r1", "decline", Some(" ")).unwrap_err().message.contains("why you decline"));
    // The user answers past the agent's claim, which the agent keeps.
    let accepted = both.answer("r1", "accept", None).unwrap();
    assert_eq!((accepted["state"].clone(), accepted["agreed"].clone()), (json!("accepted"), json!(["e1", "out"])));
    let model = both.model();
    let agreed: Vec<(&str, Option<&str>)> = model.expectations.iter().map(|line| (line.id.as_str(), line.request.as_deref())).collect();
    assert_eq!(agreed, [("e1", Some("r1")), ("out", Some("r1"))]);
    assert_eq!(model.requests[0].thread[0].by, "user");
    assert!(both.answer("r1", "decline", Some("changed my mind")).unwrap_err().message.contains("accepted already"));
    let history = both.user.call("get_history", json!({ "path": "line.json" })).unwrap();
    assert_eq!(history["entries"][0]["what"], "accept the request r1", "{history:#}");
    // Now the agent can't move the goalposts, by any operation.
    let changed = both.agent.call("write_model", json!({ "path": "line.json", "text": both.folder.read("line.json").replace(">= 70%", ">= 10%"), "overwrite": true })).unwrap_err();
    assert_eq!(changed.kind, ErrorKind::Agreed, "{changed}");
    assert!(changed.message.contains("changes the agreed expectation `e1`"), "{changed}");
    let scenario = both.agent.call("set_scenario", json!({ "path": "line.json", "name": "Without breakdowns", "length": "1:00" })).unwrap_err();
    assert!(scenario.message.contains("add_request"), "nor how it is checked: {scenario}");
    for (change, says) in [
        (json!({ "change": "set_request", "id": "r1", "words": "anything" }), "is accepted"),
        (json!({ "change": "remove_request", "id": "r1" }), "stays as the record"),
    ] {
        let refused = Both::edit(&both.agent, json!([change])).unwrap_err();
        assert!(refused.message.contains(says), "{refused}");
    }
    assert!(both.agent.call("delete_model", json!({ "path": "line.json" })).unwrap_err().kind == ErrorKind::Agreed);
    // Renaming what an agreed line names keeps it, renamed with it.
    both.agent_edits(json!([{ "change": "rename_instance", "name": "Press A", "to": "Press 1" }]));
    assert_eq!(both.model().expectations[0].text, "Press 1.working_share since start >= 70%");
}

#[test]
fn only_its_agent_revises_a_request_the_user_asked_to_change_which_then_waits_again() {
    let both = Both::new("agreeing-revise");
    both.propose();
    let other = Both::agent_named(&both.folder, "another-agent");
    both.answer("r1", "ask_for_changes", Some("ship 320 an hour")).unwrap();
    let status = both.status(&both.agent);
    let r1 = request(&status, "r1");
    assert_eq!((r1["state"].clone(), r1["waiting_for"].clone()), (json!("waiting"), json!("agent")));
    assert_eq!((r1["thread"][0]["answer"].clone(), r1["thread"][0]["comment"].clone()), (json!("ask_for_changes"), json!("ship 320 an hour")));
    assert!(status["next"].as_str().unwrap().starts_with("revise r1 as the user asked: \"ship 320 an hour\""), "{status:#}");
    // Another agent, holding the file after this one, may not revise it.
    both.agent.call("release_model", json!({ "path": "line.json" })).unwrap();
    both.agent.wait_for_runs();
    other.call("claim_model", json!({ "path": "line.json", "goal": "help", "doing": "revising" })).unwrap();
    let refused = common::edit(&other, json!({ "path": "line.json", "changes": [{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 320/h" }] })).unwrap_err();
    assert!(refused.message.contains("test-harness's request: only the agent that wrote it revises it"), "{refused}");
    let written = other.call("write_model", json!({ "path": "line.json", "text": both.folder.read("line.json").replace("300/h", "320/h"), "overwrite": true })).unwrap_err();
    assert!(written.message.contains("changes the request `r1` of test-harness"), "{written}");
    other.call("release_model", json!({ "path": "line.json" })).unwrap();
    other.wait_for_runs();
    // Its own agent revises it, which the thread notes, and it waits for the user again.
    both.agent.call("claim_model", json!({ "path": "line.json", "goal": "agree what the line must do", "doing": "revising" })).unwrap();
    both.agent_edits(json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 320/h" }]));
    let r1 = both.model().requests[0].clone();
    let note = r1.thread.last().unwrap();
    assert_eq!((note.by.as_str(), note.answer), ("test-harness", None));
    assert_eq!(note.comment.as_deref(), Some("changed `out` from `model.throughput_per_hour since start >= 300/h` to `model.throughput_per_hour since start >= 320/h`"));
    assert_eq!(r1.waiting_for(), Some(crabsim_model::WaitingFor::User));
    // Its notes come and go with its own changes, but what the user said stays.
    both.agent.call("undo_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(both.model().requests[0].thread.len(), 1);
    let mut forged: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    forged["requests"][0]["thread"] = json!([]);
    let refused = both.agent.call("write_model", json!({ "path": "line.json", "text": forged.to_string(), "overwrite": true })).unwrap_err();
    assert!(refused.message.contains("changes what the user said in the thread of `r1`"), "{refused}");
}

#[test]
fn the_user_changes_a_draft_before_answering_and_the_agent_is_told() {
    let both = Both::new("agreeing-user-draft");
    both.propose();
    // Drafting before anyone said anything isn't noted.
    both.agent_edits(json!([{ "change": "add_draft", "request": "r1", "id": "busy", "text": "Press A.blocked_share since start <= 5%" }]));
    assert!(both.model().requests[0].thread.is_empty());
    both.user_edits(json!([
        { "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 340/h" },
        { "change": "remove_draft", "request": "r1", "id": "busy" }
    ]));
    let note = both.model().requests[0].thread[0].clone();
    assert_eq!((note.by.as_str(), note.answer), ("user", None));
    assert_eq!(
        note.comment.as_deref(),
        Some("changed `out` from `model.throughput_per_hour since start >= 300/h` to `model.throughput_per_hour since start >= 340/h`; took out `busy`")
    );
    let status = both.status(&both.agent);
    assert_eq!(request(&status, "r1")["thread"][0]["by"], "user", "the agent reads what the user changed");
    both.answer("r1", "accept", None).unwrap();
    assert_eq!(both.model().expectations[1].text, "model.throughput_per_hour since start >= 340/h");
}

#[test]
fn accepting_replaces_and_removes_agreed_lines_and_supersedes_the_request_they_came_from() {
    let both = Both::new("agreeing-supersede");
    both.propose();
    both.answer("r1", "accept", None).unwrap();
    both.agent_edits(json!([{ "change": "add_request", "reason": "Press A can't ship more than the Source sends", "drafts": [
        { "id": "less", "text": "model.throughput_per_hour since start >= 200/h", "replaces": "out" },
        { "removes": "e1" }
    ] }]));
    let status = both.status(&both.agent);
    let r2 = request(&status, "r2");
    assert_eq!((r2["drafts"][0]["replaces"].clone(), r2["removes"].clone(), r2["reason"].clone()), (json!("out"), json!(["e1"]), json!("Press A can't ship more than the Source sends")));
    let accepted = both.answer("r2", "accept", None).unwrap();
    assert_eq!((accepted["agreed"].clone(), accepted["taken_out"].clone()), (json!(["less"]), json!(["e1", "out"])));
    assert_eq!(both.model().expectations.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["less"]);
    let status = both.status(&both.user);
    let r1 = request(&status, "r1");
    assert_eq!((r1["state"].clone(), r1["superseded_by"].clone()), (json!("superseded"), json!(["r2"])));
    assert_eq!(request(&status, "r2")["lines"], json!(["less"]));
}

#[test]
fn a_declined_request_stays_with_its_reason_and_only_the_user_removes_it() {
    let both = Both::new("agreeing-decline");
    both.propose();
    let declined = both.answer("r1", "decline", Some("we don't measure that line")).unwrap();
    assert_eq!(declined["state"], "declined");
    let status = both.status(&both.agent);
    let r1 = request(&status, "r1");
    assert_eq!((r1["state"].clone(), r1["thread"][0]["comment"].clone()), (json!("declined"), json!("we don't measure that line")));
    assert!(status["next"].as_str().unwrap().starts_with("agree what the model must achieve"), "{status:#}");
    let refused = Both::edit(&both.agent, json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 1/h" }])).unwrap_err();
    assert!(refused.message.contains("isn't revised: write a new request"), "{refused}");
    assert!(Both::edit(&both.agent, json!([{ "change": "remove_request", "id": "r1" }])).is_err());
    both.user_edits(json!([{ "change": "remove_request", "id": "r1" }]));
    assert!(both.model().requests.is_empty());
    // A request no one answered yet its own agent may withdraw, having read the user's change.
    both.status(&both.agent);
    both.propose();
    both.agent_edits(json!([{ "change": "remove_request", "id": "r1" }]));
}

#[test]
fn an_answer_neither_refuses_the_agents_next_change_nor_makes_the_check_stale() {
    let both = Both::new("agreeing-answer-no-change");
    both.propose();
    let checked = both.user.call("run_scenarios", json!({ "path": "line.json", "names": ["Without breakdowns"], "wait": 60 })).unwrap();
    assert_eq!(checked["status"]["summary"], "nothing agreed yet", "drafts are judged, but no verdict of a scenario rests on them");
    let r1 = request(&checked["status"], "r1");
    assert_eq!(r1["drafts"][0]["verdict"], "met", "{checked:#}");
    both.answer("r1", "accept", Some("good")).unwrap();
    let status = both.status(&both.user);
    assert_eq!((status["summary"].clone(), status["scenarios"][0]["current"].clone()), (json!("1 of 1 scenario met"), json!(true)), "the check of the drafts counts at once: {status:#}");
    assert_eq!(request(&status, "r1")["state"], "met");
    assert!(status["expectations"].as_array().unwrap().iter().all(|line| line["current"] == true && line["verdict"] == "met"), "{status:#}");
    // The agent carries on without reading the model again, and the change since the check is its
    // own, not the answer.
    both.agent_edits(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "8.5" }]));
    let history = both.user.call("get_history", json!({ "path": "line.json" })).unwrap();
    assert_eq!((history["entries"][0]["what"].clone(), history["entries"][1]["kind"].clone()), (json!("set Press A.process_time 8.5"), json!("answer")), "{history:#}");
    let status = both.status(&both.user);
    assert_eq!(status["scenarios"][0]["not_checked_since"], history["entries"][0]["number"], "{status:#}");
    // Asking for changes and declining don't refuse it either.
    both.agent_edits(json!([{ "change": "add_request", "words": "and quicker", "drafts": [{ "text": "Out.mean_lead_time_s since start <= 1min" }] }]));
    both.answer("r2", "ask_for_changes", Some("30 seconds")).unwrap();
    both.agent_edits(json!([{ "change": "set_draft", "request": "r2", "id": "e2", "text": "Out.mean_lead_time_s since start <= 30s" }]));
    both.answer("r2", "decline", Some("not needed after all")).unwrap();
    both.agent_edits(json!([{ "change": "move_instance", "name": "Out", "position": { "x": 10, "y": 0 } }]));
}

#[test]
fn the_users_answers_since_an_agent_read_the_model_are_no_conflict_for_its_expected_hash() {
    let both = Both::new("agreeing-answer-expected-hash");
    both.propose();
    let edit_from = |hash: &Value, x: u32| {
        common::edit(&both.agent, json!({ "path": "line.json", "expected_hash": hash, "changes": [{ "change": "move_instance", "name": "Out", "position": { "x": x, "y": 0 } }] }))
    };
    // The agent read the model, then the user accepted its request: what it read is still good.
    let read = both.agent.call("read_model", json!({ "path": "line.json" })).unwrap()["file_hash"].clone();
    both.answer("r1", "accept", None).unwrap();
    let edited = edit_from(&read, 1).unwrap_or_else(|error| panic!("{error}"));
    // Several in a row, an answer and the user's change to the agent's draft, carry it too.
    let proposed = both.agent_edits(json!([{ "change": "add_request", "words": "and quicker", "drafts": [{ "id": "quick", "text": "Out.mean_lead_time_s since start <= 1min" }] }]))["file_hash"].clone();
    both.answer("r2", "ask_for_changes", Some("30 seconds")).unwrap();
    common::edit(&both.user, json!({ "path": "line.json", "changes": [{ "change": "set_draft", "request": "r2", "id": "quick", "text": "Out.mean_lead_time_s since start <= 30s" }] })).unwrap();
    edit_from(&proposed, 2).unwrap_or_else(|error| panic!("{error}"));
    // A hash from before the agent's own later change is a conflict, as ever.
    assert_eq!(edit_from(&edited["file_hash"], 3).unwrap_err().kind, ErrorKind::Conflict);
    // So is one from before the user's change to the model, answered since or not.
    let mine = both.agent.call("read_model", json!({ "path": "line.json" })).unwrap()["file_hash"].clone();
    both.user_edits(json!([{ "change": "move_instance", "name": "In", "position": { "x": 5, "y": 0 } }]));
    both.answer("r2", "decline", Some("not needed")).unwrap();
    assert_eq!(edit_from(&mine, 4).unwrap_err().kind, ErrorKind::Conflict);
}

#[test]
fn reading_the_model_after_someone_elses_change_lets_the_agent_change_it() {
    let both = Both::new("agreeing-read-again");
    both.propose();
    let change = |x: u32| json!([{ "change": "move_instance", "name": "In", "position": { "x": x, "y": 0 } }]);
    // Unread, the user's change refuses the agent's next one once.
    both.user_edits(change(1));
    assert_eq!(Both::edit(&both.agent, change(2)).unwrap_err().kind, ErrorKind::ModelChanged);
    both.agent_edits(change(3));
    for (x, read) in [
        (4, json!(["read_model", { "path": "line.json" }])),
        (6, json!(["get_status", { "path": "line.json" }])),
        (8, json!(["get_attributes", { "path": "line.json", "target": { "instance": "In" } }])),
        (10, json!(["describe_model", { "path": "line.json" }])),
        (12, json!(["query_model", { "path": "line.json", "query": { "kind": "neighbours", "name": "In" } }])),
    ] {
        both.user_edits(change(x));
        both.agent.call(read[0].as_str().unwrap(), read[1].clone()).unwrap();
        let after = Both::edit(&both.agent, change(x + 1));
        assert!(after.is_ok(), "after {}: {after:?}", read[0]);
    }
    // The user reading changes nothing for the agent.
    both.user_edits(change(20));
    both.user.call("read_model", json!({ "path": "line.json" })).unwrap();
    assert_eq!(Both::edit(&both.agent, change(21)).unwrap_err().kind, ErrorKind::ModelChanged);
}

#[test]
fn an_agent_cant_slip_an_answer_in_by_writing_or_adopting_the_file() {
    let both = Both::new("agreeing-sideways");
    both.propose();
    let mut agreed: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    agreed["requests"][0]["state"] = json!("accepted");
    let written = both.agent.call("write_model", json!({ "path": "line.json", "text": agreed.to_string(), "overwrite": true })).unwrap_err();
    assert!(written.message.contains("accepts the request `r1`"), "{written}");
    let mut own: Value = serde_json::from_str(LINE).unwrap();
    own["expectations"] = json!([{ "id": "busy", "text": "Press A.working_share since start >= 1%" }]);
    let added = both.agent.call("write_model", json!({ "path": "line.json", "text": own.to_string(), "overwrite": true })).unwrap_err();
    assert!(added.message.contains("adds `busy` to the agreed expectations"), "{added}");
    // Written outside crabsim, it still can't be adopted by the agent, only by the user.
    both.folder.write("line.json", &agreed.to_string());
    assert_eq!(both.agent.call("adopt_model", json!({ "path": "line.json" })).unwrap_err().kind, ErrorKind::Agreed);
    both.user.set_take_over(true);
    both.user.call("adopt_model", json!({ "path": "line.json" })).unwrap();
    // The same instance under the same name is the same subject, but another one isn't.
    both.user_edits(json!([{ "change": "add_expectation", "id": "e1", "text": "Press A.working_share since start >= 70%" }]));
    both.agent.call("get_status", json!({ "path": "line.json" })).unwrap();
    let mut swapped: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    swapped["instances"][1]["stream"] = json!(99);
    let refused = both.agent.call("write_model", json!({ "path": "line.json", "text": swapped.to_string(), "overwrite": true })).unwrap_err();
    assert!(refused.message.contains("changes the agreed expectation `e1`"), "{refused}");
}

#[test]
fn a_file_of_the_older_version_is_answered_as_requests_and_saved_in_the_new_form() {
    let folder = TempFolder::new("agreeing-older");
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    let mut older: Value = serde_json::from_str(&LINE.replace("\"format_version\":3", "\"format_version\":2")).unwrap();
    older["expectations"] = json!([
        { "id": "busy", "text": "Press A.working_share since start >= 70%" },
        { "id": "mine", "text": "Out.mus_in since start >= 1", "state": "accepted" }
    ]);
    older["requests"] = json!([{ "id": "r1", "words": "keep the press busy", "expectations": ["busy"], "state": "built" }]);
    user.call("write_model", json!({ "path": "line.json", "text": older.to_string() })).unwrap();
    let saved = folder.read("line.json");
    assert!(saved.contains("\"format_version\": 5") && saved.contains("\"drafts\"") && !saved.contains("\"built\""), "{saved}");
    let status = user.call("get_status", json!({ "path": "line.json" })).unwrap();
    assert_eq!(request(&status, "r1")["drafts"][0]["id"], "busy", "{status:#}");
    user.call("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })).unwrap();
    let model = crabsim_model::load(&folder.read("line.json")).unwrap();
    assert_eq!(model.expectations.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["mine", "busy"]);
}

/// The user changes or removes a draft in the window while the agent holds the model (spec issue
/// 172, PR 4): as part of answering, it passes the agent's claim as an answer does and never
/// refuses the agent's next change, and it is refused if the agent revised the draft since the
/// user read it, naming the agent's new text.
#[test]
fn the_user_changes_a_draft_past_the_agents_claim_unless_the_agent_revised_it_since() {
    let both = Both::new("agreeing-draft-past-claim");
    both.propose();
    both.agent_edits(json!([{ "change": "add_draft", "request": "r1", "id": "busy", "text": "Press A.blocked_share since start <= 5%" }]));
    let edit = |changes: Value| Both::edit(&both.user, changes);
    // No take-over: the agent waits for the user's answer, which this is part of.
    edit(json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 340/h", "was": "model.throughput_per_hour since start >= 300/h" }])).unwrap();
    edit(json!([{ "change": "remove_draft", "request": "r1", "id": "busy", "was": "Press A.blocked_share since start <= 5%" }])).unwrap();
    assert_eq!(both.model().requests[0].drafts.len(), 2);
    assert_eq!(both.model().requests[0].thread.len(), 2, "each noted, so the agent learns of it");
    // The agent carries on without reading the model again, and still holds it.
    both.agent_edits(json!([{ "change": "move_instance", "name": "Out", "position": { "x": 9, "y": 0 } }]));
    let editors = both.user.call("get_editors", json!({})).unwrap();
    assert_eq!(editors["files"][0]["claim"]["client"], "test-harness", "{editors:#}");
    // The agent revises the draft meanwhile: the user's change from the old text is refused.
    both.agent_edits(json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 320/h" }]));
    let before = both.folder.read("line.json");
    let refused = edit(json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 350/h", "was": "model.throughput_per_hour since start >= 340/h" }])).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Conflict, "{refused}");
    assert!(refused.message.contains("`model.throughput_per_hour since start >= 320/h`"), "names the agent's new text: {refused}");
    let removal = edit(json!([{ "change": "remove_draft", "request": "r1", "id": "out", "was": "model.throughput_per_hour since start >= 340/h" }])).unwrap_err();
    assert_eq!(removal.kind, ErrorKind::Conflict, "{removal}");
    assert_eq!(both.folder.read("line.json"), before, "nothing changed");
    // Any other change of the user's still asks for a take-over while the agent holds the model.
    let mixed = edit(json!([
        { "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 350/h" },
        { "change": "move_instance", "name": "Out", "position": { "x": 3, "y": 0 } }
    ]))
    .unwrap_err();
    assert_eq!(mixed.kind, ErrorKind::NotEditor, "{mixed}");
    assert_eq!(edit(json!([{ "change": "remove_request", "id": "r1" }])).unwrap_err().kind, ErrorKind::NotEditor);
    // Without `was`, as an agent's own revision is, nothing is compared.
    edit(json!([{ "change": "set_draft", "request": "r1", "id": "out", "text": "model.throughput_per_hour since start >= 350/h" }])).unwrap();
    both.agent_edits(json!([{ "change": "move_instance", "name": "Out", "position": { "x": 10, "y": 0 } }]));
}

/// A line of each subject kind: an instance, a class with `every` and `mean`, an MU class, a
/// "needed" line counting a class's Stations, the model, and an instance's line naming an MU class.
const EVERY_SUBJECT: &str = r#"{"format_version":3,"classes":[{"name":"Press","parent":"Station"},{"name":"Part","parent":"MU"}],"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10","mu_class":"Part","limit":5}},
  {"name":"Press A","class":"Press","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

/// The lines `agree_on_every_subject` agrees, by id.
const SUBJECT_LINES: [(&str, &str); 7] = [
    ("inst", "Press A.working_share since start >= 10%"),
    ("every", "every Press.working_share since start >= 10%"),
    ("mean", "mean Press.working_share since start >= 10%"),
    ("fleet", "Part.mus now = 5"),
    ("needed", "Press.count = needed for 60/h, 100% Part"),
    ("model", "model.throughput_per_hour since start >= 1/h"),
    ("entering", "Press A.entering_mu.class = Part"),
];

/// The user and an agent on `EVERY_SUBJECT`, the user having accepted the agent's request of
/// `SUBJECT_LINES`.
fn agree_on_every_subject(name: &str) -> Both {
    let folder = TempFolder::new(name);
    let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": EVERY_SUBJECT })).unwrap();
    let agent = Both::agent_named(&folder, "test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "agree what the line must do", "doing": "proposing" })).unwrap();
    let both = Both { folder, user, agent };
    let drafts: Vec<Value> = SUBJECT_LINES.iter().map(|(id, text)| json!({ "id": id, "text": text })).collect();
    both.agent_edits(json!([{ "change": "add_request", "words": "keep the line going", "drafts": drafts }]));
    both.answer("r1", "accept", None).unwrap();
    both.agent.call("read_model", json!({ "path": "line.json" })).unwrap();
    both
}

#[test]
fn an_unchanged_agreed_line_is_never_counted_as_changed_whatever_its_subject() {
    // Issue 319: a line on an MU class was always counted as changed, which refused every change
    // an agent made to the file, the request asking to replace the line too.
    let both = agree_on_every_subject("agreeing-every-subject");
    // Asking first: a batch changing only the agent's own requests changes no agreed line, so it
    // goes through even if comparing the lines went wrong.
    for (id, _) in SUBJECT_LINES {
        both.agent_edits(json!([{ "change": "add_request", "reason": "no longer needed", "drafts": [{ "removes": id }] }]));
    }
    both.agent_edits(json!([{ "change": "add_request", "reason": "the fleet may shrink", "drafts": [{ "id": "fleet-max", "text": "Part.mus always <= 5", "replaces": "fleet" }] }]));
    both.agent_edits(json!([{ "change": "move_instance", "name": "Out", "position": { "x": 9, "y": 9 } }]));
    both.agent_edits(json!([{ "change": "set_attribute", "target": { "instance": "Press A" }, "attribute": "process_time", "value": "7" }]));
    let lines: Vec<String> = both.model().expectations.iter().map(|line| line.text.clone()).collect();
    assert_eq!(lines, SUBJECT_LINES.iter().map(|(_, text)| text.to_string()).collect::<Vec<_>>());
}

#[test]
fn an_agreed_line_follows_a_rename_of_its_class_or_mu_class() {
    let both = agree_on_every_subject("agreeing-class-renames");
    both.agent_edits(json!([{ "change": "rename_class", "name": "Part", "to": "Piece" }]));
    both.agent_edits(json!([{ "change": "rename_class", "name": "Press", "to": "Presse" }]));
    both.agent_edits(json!([{ "change": "rename_instance", "name": "Press A", "to": "Presse A" }]));
    let lines: Vec<String> = both.model().expectations.iter().map(|line| line.text.clone()).collect();
    assert_eq!(lines, [
        "Presse A.working_share since start >= 10%",
        "every Presse.working_share since start >= 10%",
        "mean Presse.working_share since start >= 10%",
        "Piece.mus now = 5",
        "Presse.count = needed for 60/h, 100% Piece",
        "model.throughput_per_hour since start >= 1/h",
        "Presse A.entering_mu.class = Piece",
    ]);
}

#[test]
fn an_agent_still_cant_change_an_agreed_line_on_an_mu_class() {
    let both = agree_on_every_subject("agreeing-mu-class-line");
    // Writing the whole file with the line on another MU class is refused.
    let mut model = both.model();
    model.classes.push(crabsim_model::Class::new("Bolt", "MU"));
    model.expectations.iter_mut().find(|line| line.id == "fleet").unwrap().text = "Bolt.mus now = 5".to_string();
    let written = both.agent.call("write_model", json!({ "path": "line.json", "text": model.save(), "overwrite": true })).unwrap_err();
    assert_eq!(written.kind, ErrorKind::Agreed, "{written}");
    assert!(written.message.contains("changes the agreed expectation `fleet`"), "{written}");
    // Two MU classes renamed in one batch can't swap the lines on them.
    let mut model = both.model();
    model.classes.push(crabsim_model::Class::new("Bolt", "MU"));
    both.user.set_take_over(true);
    both.user.call("write_model", json!({ "path": "line.json", "text": model.save(), "overwrite": true })).unwrap();
    both.user.set_take_over(false);
    both.agent.call("read_model", json!({ "path": "line.json" })).unwrap();
    let mut swapped = both.model();
    for class in swapped.classes.iter_mut() {
        class.name = match class.name.as_str() {
            "Part" => "Piece".to_string(),
            "Bolt" => "Screw".to_string(),
            name => name.to_string(),
        };
    }
    for instance in swapped.instances.iter_mut().filter(|instance| instance.attributes.mu_class.as_deref() == Some("Part")) {
        instance.attributes.mu_class = Some("Piece".to_string());
    }
    for line in swapped.expectations.iter_mut() {
        line.text = line.text.replace("Part", "Screw");
    }
    let refused = both.agent.call("write_model", json!({ "path": "line.json", "text": swapped.save(), "overwrite": true })).unwrap_err();
    assert!(refused.message.contains("changes the agreed expectation `fleet`"), "{refused}");
}
