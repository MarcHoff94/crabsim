//! Saving the files with an undo history (ADR 0048, spec issue 475): a change the history can't keep
//! says so. That a step saves every file or none is tested in `src/saving.rs`, which can refuse one.

mod common;

use common::Setup;
use serde_json::{json, Value};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Out","exit":1,"entrance":1}]}"#;

fn line(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup
}

fn moved(x: f64) -> Value {
    json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": x, "y": 0 } }] })
}

#[test]
fn a_change_the_history_cant_keep_is_saved_and_says_it_cant_be_undone() {
    let setup = line("unkept");
    assert!(setup.ok("move_instances", moved(7.0)).get("cant_be_undone").is_none());

    let kept = rusqlite::Connection::open(setup.folder.file()).unwrap();
    kept.execute_batch("DROP TABLE entries").unwrap();

    let says = |answer: &Value| {
        let why = answer["cant_be_undone"].as_str().unwrap_or_else(|| panic!("{answer}")).to_string();
        assert!(why.contains("is saved, but it can't be undone, nor can those before it"), "{why}");
    };
    says(&setup.ok("move_instances", moved(8.0)));
    says(&setup.ok("run_commands", json!({ "path": "line.json", "commands": "move Out to 9 0" })));
    says(&setup.catalogue.call_together("line.json", vec![("move_instances".into(), moved(10.0))]).unwrap());
    says(&setup.ok("write_model", json!({ "path": "line.json", "text": LINE, "overwrite": true })));
    assert!(setup.ok("read_model", json!({ "path": "line.json" })).to_string().contains("Drain"));
    setup.ok("set_layout", json!({ "path": "layouts/hall.json" }));
    says(&setup.ok("set_layout", json!({ "path": "layouts/hall.json", "description": "Hall 3" })));
    let code = |text: &str| json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": text });
    setup.ok("write_code", code("// one"));
    says(&setup.ok("write_code", code("// two")));
}

#[test]
fn a_file_that_isnt_one_is_refused_and_leaves_nothing() {
    let setup = line("in-the-way");
    setup.folder.write("copy.json/in the way", "");
    let refused = setup.err("copy_model", json!({ "from": "line.json", "to": "copy.json" }));
    assert_eq!(refused["kind"], "already_exists", "{refused}");
    assert!(setup.folder.read_bytes("copy.json").is_none());
}
