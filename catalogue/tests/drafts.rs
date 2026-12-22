//! An agent's drafts and a regenerated model keeping what the user agreed (spec issue 251, PR 1),
//! through `call(name, JSON)`: `write_model`, `edit_model` and `run_commands` load a `file` from
//! the agent's own drafts folder, removed once written and kept when refused, and a whole model
//! written without its agreed parts keeps the file's.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Source every 10 s, Press A 8 s, then a Drain.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

struct Folder {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Folder {
    /// A models folder with `line.json` written by the user, and an agent called `test-harness`
    /// holding it.
    fn new(name: &str) -> Folder {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        let agent = Folder::agent(&folder, "test-harness");
        agent.call("claim_model", json!({ "path": "line.json", "goal": "regenerate the line", "doing": "loading drafts" })).unwrap();
        Folder { folder, user, agent }
    }

    fn agent(folder: &TempFolder, name: &str) -> Catalogue {
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.set_client_name(name);
        agent
    }

    /// Writes a draft into the agent's drafts folder, giving its path.
    fn draft(&self, file: &str, text: &str) -> PathBuf {
        let path = self.agent.drafts_folder().expect("an agent has a drafts folder").join(file);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn model(&self) -> crabsim_model::Model {
        crabsim_model::load(&self.folder.read("line.json")).unwrap()
    }

    /// The user agrees `text` about the line, as `e1`.
    fn agree(&self, text: &str) {
        self.user.set_take_over(true);
        common::edit(&self.user, json!({ "path": "line.json", "changes": [{ "change": "add_expectation", "id": "e1", "text": text }] })).unwrap();
        self.user.set_take_over(false);
        self.agent.call("read_model", json!({ "path": "line.json" })).unwrap();
    }
}

/// Press A's process time as the file gives it.
fn process_time(model: &crabsim_model::Model) -> Option<Value> {
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    saved["instances"].as_array().unwrap().iter().find(|instance| instance["name"] == "Press A").map(|instance| instance["attributes"]["process_time"].clone())
}

#[test]
fn an_agents_drafts_folder_is_made_in_crabsims_folder_under_its_name() {
    let folder = Folder::new("drafts-folder");
    let drafts = folder.agent.drafts_folder().unwrap();
    assert!(drafts.is_dir(), "made as the agent's name became known: {}", drafts.display());
    assert!(drafts.ends_with(".crabsim/drafts/test-harness"), "{}", drafts.display());
    assert_eq!(folder.user.drafts_folder(), None, "the user has none");
    let odd = Folder::agent(&folder.folder, "../Claude Code");
    let odd = odd.drafts_folder().unwrap();
    assert!(odd.ends_with(".crabsim/drafts/-Claude-Code"), "a name made safe as a folder's: {}", odd.display());
}

#[test]
fn write_model_loads_a_draft_and_removes_it_once_written() {
    let folder = Folder::new("drafts-write");
    let generated = LINE.replace(r#""process_time":"8""#, r#""process_time":"6""#);
    let draft = folder.draft("line.json", &generated);
    let written = folder.agent.call("write_model", json!({ "path": "line.json", "file": "line.json", "overwrite": true })).unwrap();
    assert_eq!(written["saved"], "canonical", "{written}");
    assert_eq!(process_time(&folder.model()), process_time(&crabsim_model::load(&generated).unwrap()), "the draft's model");
    assert!(!draft.exists(), "removed once written");
}

#[test]
fn a_draft_with_problems_is_saved_as_given_and_removed() {
    let folder = Folder::new("drafts-problems");
    let draft = folder.draft("broken.json", r#"{"format_version":3,"instances":[{"name":"A","class":"Nothing"}]}"#);
    let written = folder.agent.call("write_model", json!({ "path": "new.json", "file": "broken.json" }));
    // A new file needs a claim of its own first.
    assert_eq!(written.unwrap_err().kind, ErrorKind::NotEditor);
    assert!(draft.exists(), "kept when refused");
    folder.agent.call("claim_model", json!({ "path": "new.json", "goal": "a new model", "doing": "writing" })).unwrap();
    let written = folder.agent.call("write_model", json!({ "path": "new.json", "file": "broken.json" })).unwrap();
    assert_eq!(written["saved"], "as_given", "{written}");
    assert!(!written["problems"].as_array().unwrap().is_empty());
    assert!(!draft.exists(), "removed once written, problems or not");
}

#[test]
fn a_change_operation_loads_its_list_from_a_draft() {
    let folder = Folder::new("drafts-edit");
    let draft = folder.draft("values.json", r#"[{"name": "Press A", "attribute": "process_time", "value": "5"}]"#);
    let edited = folder.agent.call("set_instance_values", json!({ "path": "line.json", "file": "values.json" })).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(edited["changed"], 1);
    assert_eq!(process_time(&folder.model()), Some(json!("00:00:05")));
    assert!(!draft.exists(), "removed once written");
    // Or an object holding the list under the field's name.
    folder.draft("values.json", r#"{"values": [{"name": "Press A", "attribute": "process_time", "value": "6"}]}"#);
    folder.agent.call("set_instance_values", json!({ "path": "line.json", "file": "values.json" })).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(process_time(&folder.model()), Some(json!("00:00:06")));
}

#[test]
fn a_refused_list_keeps_its_draft() {
    let folder = Folder::new("drafts-edit-refused");
    let draft = folder.draft("values.json", r#"[{"name": "Nobody", "attribute": "process_time", "value": "5"}]"#);
    let refused = folder.agent.call("set_instance_values", json!({ "path": "line.json", "file": "values.json" })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::InvalidInput, "{refused}");
    assert!(draft.exists(), "kept, so the agent fixes it and sends it again");
    let draft = folder.draft("not-json.json", "this isn't a list");
    let refused = folder.agent.call("set_instance_values", json!({ "path": "line.json", "file": "not-json.json" })).unwrap_err();
    assert!(refused.message.contains("the draft `not-json.json` isn't JSON"), "{refused}");
    assert!(draft.exists());
}

#[test]
fn run_commands_loads_a_draft_of_one_command_a_line() {
    let folder = Folder::new("drafts-commands");
    let draft = folder.draft("commands.txt", "set Press A.process_time 0:07\n\nrename Out to Shipping\n");
    let ran = folder.agent.call("run_commands", json!({ "path": "line.json", "file": "commands.txt" })).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(ran["commands"], 2, "{ran}");
    let model = folder.model();
    assert!(model.instances.iter().any(|instance| instance.name == "Shipping"));
    assert!(!draft.exists(), "removed once written");
}

#[test]
fn exactly_one_of_the_text_and_a_draft_is_given() {
    let folder = Folder::new("drafts-one-of");
    folder.draft("line.json", LINE);
    for (operation, inline) in [("write_model", json!({ "text": LINE, "overwrite": true })), ("add_instances", json!({ "instances": [] })), ("run_commands", json!({ "commands": "rename Out to Shipping" }))] {
        let mut both = inline.clone();
        both["path"] = json!("line.json");
        both["file"] = json!("line.json");
        let refused = folder.agent.call(operation, both).unwrap_err();
        assert!(refused.message.contains("not both and not neither"), "{operation}: {refused}");
        let neither = json!({ "path": "line.json", "overwrite": true });
        let neither = if operation == "write_model" { neither } else { json!({ "path": "line.json" }) };
        let refused = folder.agent.call(operation, neither).unwrap_err();
        assert!(refused.message.contains("not both and not neither"), "{operation}: {refused}");
    }
}

#[test]
fn an_agent_loads_only_from_its_own_drafts_folder() {
    let folder = Folder::new("drafts-own");
    let other = Folder::agent(&folder.folder, "other-harness");
    std::fs::write(other.drafts_folder().unwrap().join("line.json"), LINE).unwrap();
    folder.folder.write("elsewhere.json", LINE);
    for file in ["../other-harness/line.json", "../../elsewhere.json", "/etc/passwd", "missing.json"] {
        let refused = folder.agent.call("write_model", json!({ "path": "line.json", "file": file, "overwrite": true })).unwrap_err();
        assert!(matches!(refused.kind, ErrorKind::OutsideModelsFolder | ErrorKind::NotFound), "{file}: {refused}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(folder.folder.join("elsewhere.json"), folder.agent.drafts_folder().unwrap().join("link.json")).unwrap();
        let refused = folder.agent.call("write_model", json!({ "path": "line.json", "file": "link.json", "overwrite": true })).unwrap_err();
        assert_eq!(refused.kind, ErrorKind::OutsideModelsFolder, "a link out of the folder: {refused}");
    }
    folder.user.set_take_over(true);
    let refused = folder.user.call("write_model", json!({ "path": "line.json", "file": "line.json", "overwrite": true })).unwrap_err();
    assert!(refused.message.contains("only an agent has a drafts folder"), "{refused}");
}

#[test]
fn a_regenerated_model_without_its_agreed_parts_keeps_the_files() {
    let folder = Folder::new("drafts-keep-agreed");
    folder.agree("Press A.working_share since start >= 70%");
    common::edit(&folder.agent, json!({ "path": "line.json", "changes": [{ "change": "add_request", "reason": "a faster press", "drafts": [{ "text": "Out.throughput_per_hour since start >= 400/h" }] }] })).unwrap_or_else(|error| panic!("{error}"));
    let before = folder.model();
    // The script's model knows nothing of streams, expectations or requests, and adds a Buffer
    // ahead of the press, so the instances' order changes.
    let generated = r#"{"format_version":3,"instances":[
      {"name":"In","class":"Source","attributes":{"interval":"10"}},
      {"name":"Queue","class":"Buffer"},
      {"name":"Press A","class":"Station","attributes":{"process_time":"7"}},
      {"name":"Out","class":"Drain"}],"connections":[
      {"from":"In","to":"Queue","exit":1,"entrance":1},
      {"from":"Queue","to":"Press A","exit":1,"entrance":1},
      {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;
    let draft = folder.draft("line.json", generated);
    let written = folder.agent.call("write_model", json!({ "path": "line.json", "file": "line.json", "overwrite": true })).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(written["saved"], "canonical", "{written}");
    assert!(!draft.exists());
    let after = folder.model();
    assert_eq!(after.expectations, before.expectations, "the agreed line kept");
    assert_eq!(after.requests, before.requests, "the request kept");
    let stream = |model: &crabsim_model::Model, name: &str| model.instances.iter().find(|instance| instance.name == name).unwrap().stream;
    for name in ["In", "Press A", "Out"] {
        assert_eq!(stream(&after, name), stream(&before, name), "{name} keeps its stream, so its random numbers");
    }
    assert!(stream(&after, "Queue").is_some_and(|queue| ["In", "Press A", "Out"].iter().all(|name| stream(&after, name) != Some(queue))), "the new instance gets a stream of its own");
}

#[test]
fn a_regenerated_model_giving_agreed_parts_is_compared_as_ever() {
    let folder = Folder::new("drafts-gives-agreed");
    folder.agree("Press A.working_share since start >= 70%");
    let mut generated: Value = serde_json::from_str(LINE).unwrap();
    generated["expectations"] = json!([{ "id": "e1", "text": "Press A.working_share since start >= 50%" }]);
    folder.draft("line.json", &generated.to_string());
    let refused = folder.agent.call("write_model", json!({ "path": "line.json", "file": "line.json", "overwrite": true })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Agreed, "{refused}");
    assert!(folder.agent.drafts_folder().unwrap().join("line.json").exists(), "kept when refused");
}

#[test]
fn an_agent_removing_an_instance_an_agreed_line_names_is_refused_though_it_would_add_it_again() {
    let folder = Folder::new("drafts-renewed");
    folder.agree("Press A.working_share since start >= 70%");
    let before = folder.model();
    // Each call is saved whatever problems it leaves (spec issue 353, PR E4), but removing what an
    // agreed line names, meaning to add it again in the next call, stays refused.
    let refused = folder.agent.call("remove_instances", json!({ "path": "line.json", "names": ["Press A"] })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Agreed, "{refused}");
    assert!(refused.message.contains("names/0 (Press A)"), "{refused}");
    let again = folder.agent.call("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Press A", "class": "Station" }] })).unwrap_err();
    assert_eq!(again.kind, ErrorKind::InvalidInput, "{again}");
    assert_eq!(folder.model().instances.len(), before.instances.len(), "nothing was written");
    // Removing the agreed line itself is the user's.
    let refused = folder.agent.call("remove_expectations", json!({ "path": "line.json", "ids": ["e1"] })).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotAllowed, "{refused}");
}
