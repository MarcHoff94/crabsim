//! Requests in a model file (ADR 0030, amended on 2026-11-28 after two agent trials): read,
//! checked, saved canonical, judged as drafts, and older files converted as they are read.

use crabsim::SimTime;
use crabsim_model::{load, Answer, Draft, LinePlace, RequestState};
use serde_json::{json, Value};

/// Source every 10 s, Press A 8 s, Buffer, Press B 12 s, Drain, with `expectations`, `requests`
/// and `stages` as given.
fn line(expectations: Value, requests: Value, stages: Value) -> String {
    let mut model = json!({
        "format_version": 3,
        "classes": [{ "name": "Press", "parent": "Station" }],
        "instances": [
            { "name": "Source", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Press A", "class": "Press", "attributes": { "process_time": "8" } },
            { "name": "Buffer", "class": "Buffer" },
            { "name": "Press B", "class": "Press", "attributes": { "process_time": "12" } },
            { "name": "Drain", "class": "Drain" }
        ],
        "connections": [
            { "from": "Source", "to": "Press A", "exit": 1, "entrance": 1 },
            { "from": "Press A", "to": "Buffer", "exit": 1, "entrance": 1 },
            { "from": "Buffer", "to": "Press B", "exit": 1, "entrance": 1 },
            { "from": "Press B", "to": "Drain", "exit": 1, "entrance": 1 }
        ],
        "expectations": expectations,
        "requests": requests
    });
    if !stages.is_null() {
        model["stages"] = stages;
    }
    model.to_string()
}

fn problems(text: &str) -> Vec<String> {
    load(text).expect_err("the file has problems").iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn has(found: &[String], expected: &str) {
    assert!(found.iter().any(|problem| problem.starts_with(expected)), "no {expected:?} in {found:#?}");
}

/// The user's `r1`, accepted with `busy` and `full`, and an agent's own `r2`, waiting after the
/// user asked for changes, replacing `full`, removing `busy` and adding `rate`.
fn two_requests() -> String {
    line(
        json!([
            { "id": "busy", "text": "every Press.working_share since start >= 60%", "request": "r1" },
            { "id": "full", "text": "Buffer.mus always <= 20", "request": "r1", "length": "8:00:00" }
        ]),
        json!([
            { "id": "r1", "words": "the presses must earn their keep", "agent": "claude-code", "restatement": "both Presses working at least 60% of the time, and the Buffer never over 20",
              "drafts": [{ "id": "busy", "text": "every Press.working_share since start >= 60%" }, { "id": "full", "text": "Buffer.mus always <= 20", "length": "8:00:00" }],
              "thread": [{ "at": "2026-11-28T10:00:00Z", "by": "user", "answer": "accept" }], "state": "accepted" },
            { "id": "r2", "reason": "Press B is slower than the Source, so the Buffer fills without end", "agent": "claude-code",
              "drafts": [
                  { "id": "fuller", "text": "Buffer.mus always <= 400", "replaces": "full", "assumptions": "an eight-hour shift" },
                  { "removes": "busy" },
                  { "id": "rate", "text": "model.throughput_per_hour since start >= 280/h", "stage": "validation", "observations": 30 }
              ],
              "thread": [{ "at": "2026-11-28T11:00:00Z", "by": "user", "answer": "ask_for_changes", "comment": "keep busy" }] }
        ]),
        json!({ "verification": { "length": "2d" }, "validation": { "length": "30d", "warm_up": "1d", "observations": 20 } }),
    )
}

#[test]
fn requests_with_their_origin_drafts_and_thread_are_read_and_saved_canonical() {
    let model = load(&two_requests()).unwrap();
    let (r1, r2) = (&model.requests[0], &model.requests[1]);
    assert_eq!((r1.words.as_deref(), r1.reason.as_deref(), r1.state), (Some("the presses must earn their keep"), None, RequestState::Accepted));
    assert_eq!((r2.words.as_deref(), r2.agent.as_deref(), r2.state), (None, Some("claude-code"), RequestState::Waiting), "waiting by default");
    assert_eq!(r2.drafts[0].replaces.as_deref(), Some("full"));
    assert_eq!(r2.drafts[1], Draft::removing("busy"));
    assert_eq!((r2.thread[0].answer, r2.thread[0].comment.as_deref()), (Some(Answer::AskForChanges), Some("keep busy")));
    assert_eq!(model.expectations[0].request.as_deref(), Some("r1"));
    // The lines crabsim judges: the agreed ones, then the waiting request's drafts, not the
    // accepted one's record.
    let lines: Vec<(&str, LinePlace)> = model.lines().iter().map(|line| (line.expectation.id.as_str(), line.place)).collect();
    assert_eq!(
        lines,
        [("busy", LinePlace::Agreed(0)), ("full", LinePlace::Agreed(1)), ("fuller", LinePlace::Draft { request: 1, draft: 0 }), ("rate", LinePlace::Draft { request: 1, draft: 2 })]
    );
    assert_eq!(model.line_pointer(3), "/requests/1/drafts/2");
    // A waiting draft counts in a scenario with the settings it was to be checked with, as an
    // agreed line does.
    let of = |index: usize| {
        let name = &model.line(index).scenarios[0];
        let run = model.in_scenario(name).unwrap().unwrap();
        assert!(run.lines.contains(&index));
        run.settings
    };
    let day = SimTime::from_secs(86_400);
    assert_eq!(of(1), crabsim_model::Settings { length: SimTime::from_secs(8 * 3600), warm_up: SimTime::ZERO, observations: 1 });
    assert_eq!(of(3), crabsim_model::Settings { length: SimTime::from_secs(30 * 86_400), warm_up: day, observations: 30 });
    assert_eq!(model.lines_in("Without breakdowns"), [0, 2], "drafts judged too");
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved);
    assert!(!saved.contains("\"waiting\""), "the default isn't written: {saved}");
}

#[test]
fn accepting_through_the_model_applies_replacements_and_removals_and_supersedes() {
    let mut model = load(&two_requests()).unwrap();
    model.answer("r2", Answer::Accept, None, "2026-11-28T12:00:00Z").unwrap();
    let agreed: Vec<(&str, Option<&str>)> = model.expectations.iter().map(|line| (line.id.as_str(), line.request.as_deref())).collect();
    assert_eq!(agreed, [("fuller", Some("r2")), ("rate", Some("r2"))], "fuller in full's place, busy gone, rate added");
    assert_eq!(model.expectations[0].assumptions.as_deref(), Some("an eight-hour shift"));
    assert_eq!(model.standing("r1", |_| None, |_| false), crabsim_model::Standing::Superseded);
    assert_eq!(model.superseded_by("r1"), ["r2"]);
    // What crabsim saves after it reads as it is.
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
}

#[test]
fn a_request_that_doesnt_fit_is_a_problem_where_it_is() {
    let text = line(
        json!([
            { "id": "busy", "text": "every Press.working_share since start >= 60%", "request": "r9" },
            { "id": "full", "text": "Buffer.mus always <= 20", "observations": 0 }
        ]),
        json!([
            { "id": "r1", "words": "", "state": "met" },
            { "id": "r1", "words": "again", "reason": "and mine" },
            { "id": "r3", "reason": "stricter", "agent": "",
              "drafts": [
                  { "id": "busy", "text": "Press A.working_share since start >= 70%" },
                  { "id": "new", "text": "Press Z.working_share since start >= 70%" },
                  { "id": "new", "text": "Drain.mus_in since start >= 1", "replaces": "missing" },
                  { "removes": "full", "id": "x" },
                  { "removes": "full" }
              ],
              "thread": [
                  { "at": "2026-11-28T10:00:00Z", "by": "claude-code", "answer": "accept" },
                  { "at": "2026-11-28T10:00:00Z", "by": "user", "answer": "decline" },
                  { "at": "", "by": "user", "comment": "changed new" },
                  { "by": "user", "answer": "yes" }
              ] },
            { "id": "r4", "words": "faster", "drafts": [{ "id": "new", "text": "Drain.mus_in since start >= 2" }] }
        ]),
        json!({ "verification": { "length": "0" }, "checking": {} }),
    );
    let found = problems(&text);
    for expected in [
        "/stages/checking: unknown field",
        "/stages/verification/length: a check runs for longer than 0",
        "/requests/0/state: a request's `state` is `waiting`, the default, `accepted` or `declined`",
        "/requests/0/words: a request needs the user's own `words`, exactly, or for an agent's own suggestion its `reason`",
        "/requests/1/id: request 0 already has this id",
        "/requests/1/reason: a request is the user's `words` or the agent's own suggestion with its `reason`, not both",
        "/requests/2/agent: a request's `agent` names the agent that wrote it",
        "/requests/2/drafts/0/id: `busy` is an agreed line's id: a draft has an id of its own",
        "/requests/2/drafts/1/text: there is no instance `Press Z`",
        "/requests/2/drafts/2/id: `new` is another draft of this request's id",
        "/requests/2/drafts/2/replaces: there is no agreed line `missing`: the agreed lines are busy, full",
        "/requests/2/drafts/3: a draft that removes a line has `removes` alone",
        "/requests/2/drafts/4/removes: another draft of this request already replaces or removes `full`",
        "/requests/2/thread/0/by: only the user answers a request",
        "/requests/2/thread/1/comment: to decline says why in its `comment`",
        "/requests/2/thread/2/at: a thread entry says when",
        "/requests/2/thread/3: `at` is missing",
        "/requests/2/thread/3/answer: `answer` is `accept`, `ask_for_changes` or `decline`",
        "/requests/3/drafts/0/id: a draft of the waiting request `r3` already has this id",
        "/expectations/0/request: there is no accepted request `r9`",
        "/expectations/1/observations: a check has from 1 to 10000 observations",
    ] {
        has(&found, expected);
    }
}

#[test]
fn a_declined_or_accepted_request_is_a_record_its_drafts_not_judged() {
    let text = line(
        json!([]),
        json!([{ "id": "r1", "words": "faster", "state": "declined",
                 "drafts": [{ "id": "gone", "text": "Press Gone.working_share since start >= 70%", "replaces": "long-gone" }],
                 "thread": [{ "at": "2026-11-28T10:00:00Z", "by": "user", "answer": "decline", "comment": "not now" }] }]),
        Value::Null,
    );
    let model = load(&text).unwrap();
    assert!(model.lines().is_empty());
    assert!(model.bound_expectations().is_empty());
}

#[test]
fn a_draft_is_warned_of_where_it_is_and_contradicts_only_what_its_request_leaves() {
    let text = line(
        json!([{ "id": "busy", "text": "Press A.working_share since start >= 70%" }]),
        json!([
            { "id": "r1", "reason": "Press A can't work that much", "drafts": [
                { "id": "idle", "text": "Press A.working_share since start <= 50%", "replaces": "busy" },
                { "id": "never", "text": "Press A.working_share since start >= 120%" }
            ] },
            { "id": "r2", "words": "less", "drafts": [{ "id": "less", "text": "Press A.working_share since start <= 50%" }] }
        ]),
        Value::Null,
    );
    let model = load(&text).unwrap();
    let warnings: Vec<String> = model.scenario_bounds("Without breakdowns").iter().map(|warning| format!("{}: {}", warning.pointer, warning.message)).collect();
    assert!(warnings.iter().any(|warning| warning.starts_with("/requests/0/drafts/1/text: in \"Without breakdowns\", it can't be met: a share is at most 100%")), "{warnings:#?}");
    assert!(!warnings.iter().any(|warning| warning.starts_with("/requests/0/drafts/0")), "it replaces busy, so doesn't contradict it: {warnings:#?}");
    assert!(warnings.iter().any(|warning| warning.starts_with("/requests/1/drafts/0/text: in \"Without breakdowns\", it contradicts busy")), "r2 leaves busy: {warnings:#?}");
}

#[test]
fn an_older_file_is_read_as_requests_with_drafts_and_saved_in_the_new_form() {
    let text = line(
        json!([
            { "id": "busy", "text": "every Press.working_share since start >= 60%", "state": "accepted" },
            { "id": "full", "text": "Buffer.mus always <= 20", "state": "questioned", "question": "Press B is slower than the Source" },
            { "id": "rate", "text": "model.throughput_per_hour since start >= 280/h", "stage": "validation" },
            { "id": "out", "text": "Drain.mus_in since start >= 1", "state": "proposed" },
            { "id": "mine", "text": "Press A.working_share since start >= 10%", "state": "accepted" }
        ]),
        json!([
            { "id": "r1", "words": "the presses must earn their keep", "restatement": "both busy", "expectations": ["busy", "full"], "accepted": true, "state": "built" },
            { "id": "r2", "words": "ship something", "expectations": ["out"] }
        ]),
        Value::Null,
    );
    // Version 2 left out a proposed line's `state`, as `rate`'s is.
    let text = text.replace("\"format_version\":3", "\"format_version\":2");
    assert!(problems(&text.replace("\"format_version\":2", "\"format_version\":3")).iter().any(|problem| problem.starts_with("/expectations/0/state: an expectation has no `state` since format version 3")));
    let model = load(&text).unwrap();
    let agreed: Vec<(&str, Option<&str>)> = model.expectations.iter().map(|line| (line.id.as_str(), line.request.as_deref())).collect();
    assert_eq!(agreed, [("busy", Some("r1")), ("full", Some("r1")), ("mine", None)], "accepted and questioned lines are agreed, a request's naming it");
    let (r1, r2, r3) = (&model.requests[0], &model.requests[1], &model.requests[2]);
    assert_eq!((r1.state, r1.lines().map(|line| line.id.as_str()).collect::<Vec<_>>()), (RequestState::Accepted, vec!["busy", "full"]), "its lines kept as its record");
    assert_eq!((r2.state, r2.lines().map(|line| line.id.as_str()).collect::<Vec<_>>()), (RequestState::Waiting, vec!["out"]), "a proposed line moves into its request");
    assert_eq!(r3.id, "r3", "the next free id");
    assert_eq!((r3.words.as_deref(), r3.reason.as_deref()), (None, Some(crabsim_model::CONVERTED_REASON)), "the agent's own");
    assert_eq!(r3.lines().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["rate"], "a proposed line no request lists");
    let saved = model.save();
    assert!(saved.contains("\"format_version\": 5"), "{saved}");
    for gone in ["\"accepted\": true", "\"questioned\"", "\"question\"", "\"built\"", "\"proposed\""] {
        assert!(!saved.contains(gone), "{gone} in {saved}");
    }
    assert_eq!(load(&saved).unwrap(), model, "the new form reads as the conversion did");
}
