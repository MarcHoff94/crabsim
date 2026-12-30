//! `expected_hash`, `write_model`'s `overwrite`, and agents kept from the user's runs, through
//! `call(name, JSON)`.

mod common;

use common::{write_models, Setup, SMALL};
use crabsim_catalogue::Source;
use serde_json::json;

#[test]
fn expected_hash_refuses_a_change_based_on_an_older_reading() {
    let setup = Setup::new("expected-hash");
    setup.ok("write_model", json!({ "path": "line.json", "text": SMALL }));
    let read = setup.ok("read_model", json!({ "path": "line.json" }));
    let hash = read["file_hash"].as_str().unwrap().to_string();
    assert_eq!(hash, setup.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": "In" } }))["file_hash"]);

    let change = |expected: &str| {
        setup.catalogue.call("move_instances", json!({ "path": "line.json", "expected_hash": expected, "moves": [{ "name": "In", "position": { "x": 1, "y": 0 } }] }))
    };
    let edited = change(&hash).unwrap();
    let before = setup.folder.read("line.json");
    let refused = change(&hash).unwrap_err().to_json();
    assert_eq!(refused["kind"], "conflict", "the file changed since that reading");
    assert!(refused["message"].as_str().unwrap().contains(edited["file_hash"].as_str().unwrap()), "names the hash it has now: {refused}");
    assert_eq!(setup.folder.read("line.json"), before);

    let written = setup.err("write_model", json!({ "path": "line.json", "text": SMALL, "overwrite": true, "expected_hash": hash }));
    assert_eq!(written["kind"], "conflict");
    setup.ok("write_model", json!({ "path": "line.json", "text": SMALL, "overwrite": true, "expected_hash": edited["file_hash"] }));
    assert_eq!(setup.err("write_model", json!({ "path": "new.json", "text": SMALL, "expected_hash": hash }))["kind"], "conflict", "a file that doesn't exist has no hash");
}

#[test]
fn write_model_overwrites_only_when_asked() {
    let setup = Setup::new("overwrite");
    setup.ok("write_model", json!({ "path": "line.json", "text": SMALL }));
    let refused = setup.err("write_model", json!({ "path": "line.json", "text": SMALL }));
    assert_eq!(refused["kind"], "already_exists");
    assert!(refused["message"].as_str().unwrap().contains("overwrite"), "{refused}");
    setup.ok("write_model", json!({ "path": "line.json", "text": SMALL, "overwrite": true }));
}

#[test]
fn an_agent_can_read_but_not_forget_or_relabel_the_users_runs() {
    let setup = Setup::agent("users-runs");
    write_models(&setup.folder);
    let user = setup.folder.open(Source::Cli);
    let theirs = user.call("start_run", json!({ "model": "small.json", "length": "1:00", "observations": 1 })).unwrap()["run"].as_str().unwrap().to_string();
    let mine = setup.start(json!({ "model": "small.json", "length": "1:00", "observations": 1 }));
    setup.finished(&mine);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while user.call("run_status", json!({ "run": theirs })).unwrap()["state"] != "done" {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    setup.ok("run_results", json!({ "run": theirs }));
    for (name, input) in [("forget_run", json!({ "run": theirs })), ("label_run", json!({ "run": theirs, "label": "mine now" }))] {
        let refused = setup.err(name, input);
        assert_eq!(refused["kind"], "invalid_input", "{name}");
        assert!(refused["message"].as_str().unwrap().contains("the user"), "{name}: {refused}");
    }
    setup.ok("label_run", json!({ "run": mine, "label": "an agent's own" }));
    user.call("label_run", json!({ "run": mine, "label": "the user may" })).unwrap();
    user.call("forget_run", json!({ "run": mine })).unwrap();
}
