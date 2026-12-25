//! The command language and `run_commands` (spec issue 102): lines of commands read against a
//! model, as the window's `:` line and agents use them.

mod common;

use common::Setup;
use crabsim_catalogue::commands::{attribute, complete, find, parse, Context, Named, Parsed, WindowCommand};
use serde_json::{json, Value};

/// A Source feeding two Mills of one class, which feed a Drain, all placed.
const LINE: &str = r#"{"format_version":2,"classes":[
  {"name":"Mill","parent":"Station","attributes":{"process_time":"0:45"}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"0:30"}},
  {"name":"Mill 1","class":"Mill","position":{"x":4,"y":2}},
  {"name":"Mill 2","class":"Mill","position":{"x":4,"y":-2}},
  {"name":"Out","class":"Drain","position":{"x":8,"y":0}}],"connections":[
  {"from":"In","to":"Mill 1","exit":1,"entrance":1},
  {"from":"In","to":"Mill 2","exit":2,"entrance":1},
  {"from":"Mill 1","to":"Out","exit":1,"entrance":1},
  {"from":"Mill 2","to":"Out","exit":1,"entrance":2}]}"#;

fn model() -> crabsim_model::Model {
    crabsim_model::load(LINE).unwrap()
}

fn changes(line: &str, context: &Context) -> Vec<Value> {
    match parse(line, &model(), context) {
        Ok(Parsed::Changes(planned)) => planned.into_iter().flat_map(|command| command.changes).collect(),
        other => panic!("{line}: {other:?}"),
    }
}

fn refused(line: &str) -> String {
    parse(line, &model(), &Context::default()).expect_err(line)
}

#[test]
fn each_command_becomes_edit_model_changes() {
    let none = Context::default();
    assert_eq!(changes("connect In > Out", &none), vec![json!({ "change": "connect", "from": "In", "to": "Out" })]);
    assert_eq!(changes("connect In>Out", &none), vec![json!({ "change": "connect", "from": "In", "to": "Out" })], "spaces around > or not");
    assert_eq!(changes("connect Mill 1 >Out", &none), vec![json!({ "change": "connect", "from": "Mill 1", "to": "Out" })]);
    assert_eq!(changes("disconnect mill 1 > out", &none), vec![json!({ "change": "disconnect", "from": "Mill 1", "to": "Out" })], "ignoring case");
    assert_eq!(changes("rename Mill 2 to Drill", &none), vec![json!({ "change": "rename_instance", "name": "Mill 2", "to": "Drill" })]);
    assert_eq!(changes("remove Out", &none), vec![json!({ "change": "remove_instance", "name": "Out" })]);
    assert_eq!(
        changes("set Mill 1.proc 0:20", &none),
        vec![json!({ "change": "set_attribute", "target": { "instance": "Mill 1" }, "attribute": "process_time", "value": "0:20" })],
        "an attribute by part of its name, a time as text"
    );
    assert_eq!(
        changes("set Mill.starting_mus 1", &none),
        vec![json!({ "change": "set_attribute", "target": { "class": "Mill" }, "attribute": "starting_mus", "value": 1 })],
        "a class when no instance is called that, a number as a number"
    );
    assert_eq!(changes("restore Mill 2.process_time", &none), vec![json!({ "change": "restore_inheritance", "target": { "instance": "Mill 2" }, "attribute": "process_time" })]);
    assert_eq!(changes("move Out to 10 1", &none), vec![json!({ "change": "move_instance", "name": "Out", "position": { "x": 10.0, "y": 1.0 } })]);
    assert_eq!(changes("move Out by 2 -1", &none), vec![json!({ "change": "move_instance", "name": "Out", "position": { "x": 10.0, "y": -1.0 } })]);
    assert_eq!(changes("derive Mill as Fast mill", &none), vec![json!({ "change": "add_class", "name": "Fast mill", "parent": "Mill" })]);
    assert_eq!(changes("class rename Mill to Lathe", &none), vec![json!({ "change": "rename_class", "name": "Mill", "to": "Lathe" })]);
    assert_eq!(changes("class duplicate Mill as Mill copy", &none), vec![json!({ "change": "duplicate_class", "name": "Mill", "to": "Mill copy" })]);
    assert_eq!(changes("class remove Mill", &none), vec![json!({ "change": "remove_class", "name": "Mill", "delete_dependents": true })]);
}

#[test]
fn add_places_beside_the_selection_or_the_last_placed_or_where_it_is_told() {
    let beside_mill = Context { selected: Some("Mill 1".into()), at: None, macros: Vec::new() };
    // A Mill is 2 m long: 4 + 1 + 2 + 1.
    assert_eq!(
        changes("add Mill", &beside_mill),
        vec![json!({ "change": "add_instance", "name": "Mill 3", "class": "Mill", "position": { "x": 8.0, "y": 2.0 } })]
    );
    let line = changes("add Mill as A; add Mill as B", &beside_mill);
    assert_eq!(line[1]["position"], json!({ "x": 12.0, "y": 2.0 }), "beside the one placed before it");
    let nothing = Context { selected: None, at: Some((20.0, 5.0)), macros: Vec::new() };
    assert_eq!(changes("add Drain", &nothing)[0]["position"], json!({ "x": 20.0, "y": 5.0 }));
    assert_eq!(changes("add Drain at 1 2", &beside_mill)[0]["position"], json!({ "x": 1.0, "y": 2.0 }));
    // Stations are already in use, so a new one gets 10 s on itself, as in the window.
    assert_eq!(changes("add Station", &nothing)[0]["attributes"], json!({ "process_time": "00:00:10" }));
}

#[test]
fn a_line_reads_names_added_and_renamed_earlier_in_it() {
    let line = changes("add Mill as Drill at 6 0; connect In > Drill; rename Drill to Drill 2; set Drill 2.process_time 0:20", &Context::default());
    assert_eq!(line.len(), 4);
    assert_eq!(line[1], json!({ "change": "connect", "from": "In", "to": "Drill" }));
    assert_eq!(line[3]["target"], json!({ "instance": "Drill 2" }));
}

#[test]
fn a_refusal_names_the_command_by_its_place() {
    assert!(refused("connect In > Out; connect Mill > Out").starts_with("2nd command (connect Mill > Out): `Mill` could be `Mill 1`, `Mill 2`"), "{}", refused("connect In > Out; connect Mill > Out"));
    assert!(refused("remove Nobody").contains("no instance is called anything like `Nobody`"));
    assert!(refused("fly In").contains("there is no command `fly`"));
    assert!(refused("set In.pace 4").contains("no attribute is called anything like `pace`"), "{}", refused("set In.pace 4"));
    assert!(refused("set In").contains("name.attribute"), "{}", refused("set In"));
    assert!(refused("connect In Out").contains("write it as connect … > …"));
    assert!(refused("add Mill; goto 2d").contains("give it a line of its own"), "a line is model changes or one window command");
}

#[test]
fn window_commands_stand_alone() {
    let window = |line: &str| match parse(line, &model(), &Context::default()) {
        Ok(Parsed::Window(command)) => command,
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(window("goto 2d"), WindowCommand::GoTo(crabsim::SimTime::from_secs(2 * 86_400)));
    assert_eq!(window("speed 100"), WindowCommand::Speed(100.0));
    assert_eq!(window("seed 7"), WindowCommand::Seed(7));
    assert_eq!(window("open line.json"), WindowCommand::Open("line.json".into()));
    assert_eq!(window("validate"), WindowCommand::Validate);
    assert!(parse("goto soon", &model(), &Context::default()).is_err());
    // A time in any form, as everywhere one is entered.
    for typed in ["goto 300s", "goto 5min", "goto 0:05:00", "goto 300"] {
        assert_eq!(window(typed), WindowCommand::GoTo(crabsim::SimTime::from_secs(300)), "{typed}");
    }
}

#[test]
fn a_time_in_any_form_is_saved_as_a_model_file_writes_one() {
    let setup = setup("times-any-form");
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Mill 1.process_time 300s; set In.interval 1.5min; add failure Jam to Mill 2 availability 90% repair 120s" }));
    let model: Value = serde_json::from_str(&setup.folder.read("line.json")).unwrap();
    let attributes = |name: &str| model["instances"].as_array().unwrap().iter().find(|instance| instance["name"] == name).unwrap()["attributes"].clone();
    assert_eq!(attributes("Mill 1")["process_time"], "00:05:00");
    assert_eq!(attributes("In")["interval"], "00:01:30");
    assert_eq!(attributes("Mill 2")["failures"][0]["repair_time"]["constant"], "00:02:00");
}

#[test]
fn names_are_found_exactly_first_then_by_a_part_only_one_holds() {
    let names = ["Mill 1", "Mill 10", "Out"];
    assert_eq!(find(&names, "Mill 1", "instance"), Ok("Mill 1".into()), "exact, though Mill 10 holds it too");
    assert_eq!(find(&names, "10", "instance"), Ok("Mill 10".into()));
    assert!(find(&names, "mill", "instance").unwrap_err().contains("could be"));
}

#[test]
fn completion_offers_commands_names_and_attributes() {
    let model = model();
    assert_eq!(complete("con", &model, &[]), vec!["connect ".to_string()]);
    assert!(complete("connect In > O", &model, &[]).contains(&"connect In > Out".to_string()));
    assert!(complete("connect In>O", &model, &[]).contains(&"connect In>Out".to_string()), "without spaces too");
    assert!(complete("add M", &model, &[]).contains(&"add Mill".to_string()), "classes for add");
    assert!(complete("set Mill 1.pro", &model, &[]).contains(&"set Mill 1.process_time ".to_string()));
    assert!(complete("add Mill; con", &model, &[]).contains(&"add Mill; connect ".to_string()), "the last command of a line");
}

#[test]
fn mu_classes_are_derived_set_and_chosen_but_not_placed() {
    let none = Context::default();
    assert_eq!(changes("derive MU as Tote", &none), vec![json!({ "change": "add_class", "name": "Tote", "parent": "MU" })]);
    assert_eq!(changes("set MU.length 0.8", &none), vec![json!({ "change": "set_attribute", "target": { "class": "MU" }, "attribute": "length", "value": 0.8 })]);
    assert_eq!(
        changes("set In.mu_values {\"width\": 0.5}", &none),
        vec![json!({ "change": "set_attribute", "target": { "instance": "In" }, "attribute": "mu_values", "value": { "width": 0.5 } })]
    );
    assert_eq!(changes("derive MU as Tote; set In.mu_class Tote", &none)[1], json!({ "change": "set_attribute", "target": { "instance": "In" }, "attribute": "mu_class", "value": "Tote" }));

    let refusal = refused("add MU");
    assert!(refusal.contains("`MU` is an MU class") && refusal.contains("mu_class"), "{refusal}");
    let with_tote = crabsim_model::load(&LINE.replace(r#"{"name":"Mill","parent":"Station""#, r#"{"name":"Tote","parent":"MU"},{"name":"Mill","parent":"Station""#)).unwrap();
    assert!(!complete("add ", &with_tote, &[]).iter().any(|line| line.contains("Tote") || line.ends_with("MU")), "{:?}", complete("add ", &with_tote, &[]));
    assert!(complete("derive T", &with_tote, &[]).contains(&"derive Tote".to_string()), "derived from, like any class");
}

// ---------- run_commands ----------

fn setup(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup
}

#[test]
fn run_commands_applies_a_line_as_one_batch_and_says_what_it_placed() {
    let setup = setup("run-commands");
    let ran = setup.ok("run_commands", json!({ "path": "line.json", "commands": "add Mill as Drill; connect Mill 1 > Drill; connect Drill > Out", "selected": "Mill 1" }));
    common::assert_fits_its_schema(&setup.catalogue, "run_commands", &ran);
    assert_eq!(ran["commands"], 3);
    assert_eq!(ran["placed"], json!(["Drill"]));
    let model = crabsim_model::load(&setup.folder.read("line.json")).unwrap();
    assert_eq!(model.successors("Mill 1"), ["Out", "Drill"]);
    assert_eq!(model.instances.last().unwrap().position, Some(crabsim::Position { x: 8.0, y: 2.0, z: 0.0 }));

    // All or nothing, named by command.
    let before = setup.folder.read("line.json");
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "connect In > Out; add Mill as In" }));
    assert!(refused["message"].as_str().unwrap().contains("2nd command (add Mill as In): an instance is already called `In`"), "{refused}");
    assert_eq!(setup.folder.read("line.json"), before, "nothing changed");

    let window = setup.err("run_commands", json!({ "path": "line.json", "commands": "goto 2d" }));
    assert!(window["message"].as_str().unwrap().contains("use start_run"), "{window}");
}

#[test]
fn an_agent_needs_its_claim_to_run_commands() {
    let setup = Setup::agent("run-commands-agent");
    setup.ok("claim_model", json!({ "path": "line.json", "goal": "build a line", "doing": "writing it" }));
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("release_model", json!({ "path": "line.json" }));
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "remove Out" }));
    assert_eq!(refused["kind"], "not_editor", "{refused}");
    setup.ok("claim_model", json!({ "path": "line.json", "goal": "tidy up", "doing": "removing Out" }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "remove Out" }));
}

// ---------- macros ----------

fn with_macros(macros: &[(&str, &[&str])], selected: Option<&str>) -> Context {
    Context {
        selected: selected.map(str::to_string),
        at: Some((20.0, 0.0)),
        macros: macros.iter().map(|(name, commands)| (name.to_string(), commands.iter().map(|command| command.to_string()).collect())).collect(),
    }
}

#[test]
fn a_macro_runs_its_commands_with_its_arguments_selected_and_last_filled_in() {
    let context = with_macros(&[("feed", &["add $1", "connect $selected > $last"])], Some("Mill 1"));
    let line = match parse("@feed Drain", &model(), &context) {
        Ok(Parsed::Changes(planned)) => planned,
        other => panic!("{other:?}"),
    };
    assert_eq!(line[0].placed.as_deref(), Some("Drain 1"));
    assert_eq!(line[1].changes[0], json!({ "change": "connect", "from": "Mill 1", "to": "Drain 1" }));

    // Repeated in one line, $last follows each add, so a line builds on.
    let context = with_macros(&[("next", &["add Mill", "connect $selected > $last"])], Some("Mill 1"));
    let line = match parse("@next; @next", &model(), &context) {
        Ok(Parsed::Changes(planned)) => planned,
        other => panic!("{other:?}"),
    };
    assert_eq!(line[3].changes[0], json!({ "change": "connect", "from": "Mill 1", "to": "Mill 4" }));

    // Arguments with spaces are split at commas.
    let context = with_macros(&[("join", &["connect $1 > $2"])], None);
    match parse("@join Mill 1, Out", &model(), &context) {
        Ok(Parsed::Changes(planned)) => assert_eq!(planned[0].changes[0], json!({ "change": "connect", "from": "Mill 1", "to": "Out" })),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_macro_is_refused_without_its_arguments_or_selection_and_when_it_runs_itself() {
    let context = with_macros(&[("feed", &["add $1", "connect $selected > $last"]), ("loop", &["@loop"])], None);
    assert!(parse("@feed", &model(), &context).unwrap_err().contains("@feed needs at least 1 argument"));
    assert!(parse("@feed Drain", &model(), &context).unwrap_err().contains("select an instance first"));
    assert!(parse("@loop", &model(), &context).unwrap_err().contains("more than 8 deep"));
    assert!(parse("@nothing", &model(), &context).unwrap_err().contains("there is no macro `nothing`"));
    assert!(parse("connect In > $last", &model(), &context).unwrap_err().contains("none has yet"));
}

#[test]
fn a_macro_run_alone_may_hold_window_commands_which_run_in_order() {
    let context = with_macros(&[("tour", &["add Mill as A", "add Mill as B", "goto 1d", "remove A"])], None);
    assert_eq!(
        parse("@tour", &model(), &context),
        Ok(Parsed::Sequence(vec!["add Mill as A; add Mill as B".into(), "goto 1d".into(), "remove A".into()]))
    );
    assert!(parse("remove Out; @tour", &model(), &context).unwrap_err().contains("give it a line of its own"));
}

#[test]
fn macro_commands_save_remove_and_keep() {
    use crabsim_catalogue::commands::MacroCommand;
    let none = Context::default();
    assert_eq!(
        parse("macro line = add Station; connect $selected > $last", &model(), &none),
        Ok(Parsed::Macro(MacroCommand::Save { name: "line".into(), commands: vec!["add Station".into(), "connect $selected > $last".into()] }))
    );
    assert_eq!(parse("macro remove line", &model(), &none), Ok(Parsed::Macro(MacroCommand::Remove { name: "line".into() })));
    assert_eq!(parse("macro keep line", &model(), &none), Ok(Parsed::Macro(MacroCommand::Keep { name: "line".into() })));
    assert!(complete("@li", &model(), &["line".to_string(), "loop".to_string()]).contains(&"@line ".to_string()));
}

#[test]
fn macros_are_saved_listed_run_and_counted_through_operations() {
    let setup = setup("macros");
    let saved = setup.ok("save_macro", json!({ "name": "feed", "commands": ["add Mill", "connect $selected > $last"] }));
    common::assert_fits_its_schema(&setup.catalogue, "save_macro", &saved);
    assert_eq!(saved["author"], json!({ "kind": "user" }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "@feed; @feed", "selected": "Mill 1" }));
    let listed = setup.ok("list_macros", json!({}));
    common::assert_fits_its_schema(&setup.catalogue, "list_macros", &listed);
    assert_eq!(listed["macros"][0]["runs"], 2, "two runs in one line");
    let model = crabsim_model::load(&setup.folder.read("line.json")).unwrap();
    assert_eq!(model.successors("Mill 1"), ["Out", "Mill 3", "Mill 4"]);

    // The file sits beside the models, readable, and is never taken for one.
    assert!(setup.folder.read("macros.json").contains("\"macros_version\""));
    let models = setup.ok("list_models", json!({}));
    assert_eq!(models["models"], json!(["line.json"]));
    let refused = setup.err("write_model", json!({ "path": "macros.json", "text": "{}" }));
    assert!(refused["message"].as_str().unwrap().contains("holds the macros"), "{refused}");

    // Through the command line too.
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "macro twice = add Drain; add Drain" }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "macro remove feed" }));
    let names: Vec<String> = setup.ok("list_macros", json!({}))["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["twice"]);
    let refused = setup.err("save_macro", json!({ "name": "two words", "commands": ["add Mill"] }));
    assert!(refused["message"].as_str().unwrap().contains("be a macro"), "{refused}");
}

#[test]
fn an_agent_keeps_its_own_macros_for_its_work_and_cant_touch_the_users() {
    let user = setup("macros-agents");
    user.ok("save_macro", json!({ "name": "mine", "commands": ["add Mill"] }));
    {
        let agent = Agent(crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&user.folder.path, crabsim_catalogue::Source::Mcp)).unwrap());
        agent.ok("claim_model", json!({ "path": "line.json", "goal": "a longer line", "doing": "adding mills" }));
        let saved = agent.ok("save_macro", json!({ "name": "theirs", "commands": ["add Station"] }));
        assert_eq!(saved["author"]["kind"], "agent");
        assert_eq!(saved["author"]["goals"], json!(["a longer line"]));
        let refused = agent.err("save_macro", json!({ "name": "mine", "commands": ["remove Out"] }));
        assert!(refused["message"].as_str().unwrap().contains("the user"), "{refused}");
        let refused = agent.err("remove_macro", json!({ "name": "mine" }));
        assert!(refused["message"].as_str().unwrap().contains("the user"), "{refused}");
        let refused = agent.err("run_commands", json!({ "path": "line.json", "commands": "macro keep theirs" }));
        assert!(refused["message"].as_str().unwrap().contains("ask the user"), "{refused}");
        // While the agent works, everyone sees and can run its macro.
        let names: Vec<String> = user.ok("list_macros", json!({}))["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["mine", "theirs"]);
    }
    // The agent's process ended: its macro left the list for the archive.
    let listed = user.ok("list_macros", json!({ "archived": true }));
    let names: Vec<&str> = listed["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["mine"]);
    let archived = listed["archived"].as_array().unwrap();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0]["name"], "theirs");
    assert!(user.folder.read(".crabsim/agent-macros.jsonl").contains("\"theirs\""));
    // The user keeps it.
    let kept = user.ok("keep_macro", json!({ "archived": archived[0]["id"] }));
    assert_eq!(kept["author"], json!({ "kind": "user" }));
    let names: Vec<String> = user.ok("list_macros", json!({}))["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["mine", "theirs"]);
}

/// A second catalogue on the same folder, as an agent's MCP server opens it, ending with its
/// process when dropped.
struct Agent(crabsim_catalogue::Catalogue);

impl Agent {
    fn ok(&self, name: &str, input: Value) -> Value {
        self.0.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"))
    }

    fn err(&self, name: &str, input: Value) -> Value {
        self.0.call(name, input).expect_err("should fail").to_json()
    }
}

#[test]
fn an_attribute_beginning_with_what_was_typed_wins_over_others_holding_it() {
    use crabsim_model::Attribute;
    assert_eq!(attribute("dwell", &[]), Ok(Named::BuiltIn(Attribute::DwellingTime)), "stop_freezes_dwelling holds it too, but doesn't begin with it");
    assert_eq!(attribute("freez", &[]), Ok(Named::BuiltIn(Attribute::StopFreezesDwelling)));
    assert_eq!(attribute("proc", &[]), Ok(Named::BuiltIn(Attribute::ProcessTime)));
    assert!(attribute("t", &[]).is_err(), "several begin with it, or none does and several hold it");
}

// ---------- Failure profiles (spec issue 122, PR 3) ----------

fn failures_of(setup: &Setup, instance: &str) -> Value {
    let got = setup.ok("get_attributes", json!({ "path": "line.json", "target": { "instance": instance } }));
    got["attributes"].as_array().unwrap().iter().find(|a| a["attribute"] == "failures").unwrap().clone()
}

#[test]
fn add_failure_gives_each_instance_named_its_own_profile_and_stream() {
    let setup = Setup::new("add-failure");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure \"Tool wear\" to Mill 1, Mill 2 availability 99.9% repair 2:00" }));
    let done = setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure Jam to Mill 1 availability 0.9 repair 0:30" }));
    assert_eq!(done["notes"], json!([]));
    let mill_1 = failures_of(&setup, "Mill 1");
    assert_eq!(mill_1["from"], "instance");
    assert_eq!(
        mill_1["value"],
        json!([
            { "name": "Tool wear", "stream": 0, "availability": "99.9%", "repair_time": { "constant": "00:02:00" } },
            { "name": "Jam", "stream": 1, "availability": "90%", "repair_time": { "constant": "00:00:30" } },
        ])
    );
    assert_eq!(failures_of(&setup, "Mill 2")["value"].as_array().unwrap().len(), 1);
}

#[test]
fn a_command_refuses_as_a_whole_when_any_instance_already_has_the_name() {
    let setup = Setup::new("add-failure-twice");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure Jam to Mill 2 availability 90% repair 1:00" }));
    let before = setup.folder.read("line.json");
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "add failure Jam to Mill 1, Mill 2 availability 90% repair 1:00" }));
    assert!(refused["message"].as_str().unwrap().contains("Mill 2 already has a failure profile named \"Jam\""), "{refused}");
    assert_eq!(setup.folder.read("line.json"), before, "Mill 1 got nothing either");
}

#[test]
fn an_instance_inheriting_its_classs_profiles_gets_a_copy_first_and_is_told_so() {
    let setup = Setup::new("add-failure-inherited");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.edits(json!({ "path": "line.json", "changes": [{ "change": "set_attribute", "target": { "class": "Mill" }, "attribute": "failures",
        "value": [{ "name": "Wear", "availability": "90%", "repair_time": { "constant": "1:00" } }, { "name": "Belt", "availability": "90%", "repair_time": { "constant": "1:00" } }] }] }));
    let done = setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure Jam to Mill 1 availability 80% repair 0:20" }));
    assert_eq!(done["notes"], json!(["Mill 1 now has its own failures (2 copied from Mill)"]));
    let names: Vec<Value> = failures_of(&setup, "Mill 1")["value"].as_array().unwrap().iter().map(|p| p["name"].clone()).collect();
    assert_eq!(names, [json!("Wear"), json!("Belt"), json!("Jam")]);
    assert_eq!(failures_of(&setup, "Mill 1")["value"][2]["stream"], 2, "after the places the copied ones have");
    assert_eq!(failures_of(&setup, "Mill 2")["from"], "class", "the other still inherits");
}

#[test]
fn remove_and_rename_failure_keep_the_other_profiles_streams() {
    let setup = Setup::new("remove-rename-failure");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure A to Mill 1 availability 90% repair 1:00; add failure B to Mill 1 availability 90% repair 1:00" }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "remove failure A from Mill 1; rename failure B of Mill 1 to \"Belt jam\"" }));
    assert_eq!(failures_of(&setup, "Mill 1")["value"], json!([{ "name": "Belt jam", "stream": 1, "availability": "90%", "repair_time": { "constant": "00:01:00" } }]));
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "remove failure A from Mill 1" }));
    assert!(refused["message"].as_str().unwrap().contains("Mill 1 has no failure profile named \"A\""), "{refused}");
}

#[test]
fn add_failure_takes_a_shape_for_the_time_between_failures_or_the_time_whole() {
    let setup = Setup::new("add-failure-between");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok(
        "run_commands",
        json!({ "path": "line.json", "commands": "add failure A to Mill 1 availability 90% repair 1:00 between constant; add failure B to Mill 1 availability 90% repair 1:00 between erlang 3 on working time; add failure C to Mill 1 every 8h repair 1:00" }),
    );
    let list = failures_of(&setup, "Mill 1")["value"].clone();
    assert_eq!(list[0]["time_between_failures"], "constant");
    assert_eq!((list[1]["time_between_failures"].clone(), list[1]["time_basis"].clone()), (json!({ "erlang": { "k": 3 } }), json!("working")));
    assert_eq!(list[2], json!({ "name": "C", "stream": 2, "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "exponential": { "mean": "08:00:00" } } }));
}

#[test]
fn failure_commands_take_the_selected_instance() {
    let setup = Setup::new("failure-selected");
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("run_commands", json!({ "path": "line.json", "selected": "Out", "commands": "add failure Full to $selected availability 99% repair 5:00" }));
    assert_eq!(failures_of(&setup, "Out")["value"][0]["name"], "Full");
}

#[test]
fn a_failure_command_written_wrongly_says_how_to_write_it() {
    assert!(refused("add failure Jam to Mill 1 repair 1:00").contains("availability"));
    assert!(refused("add failure Jam to Mill 1 availability 100% repair 1:00").contains("isn't an availability"));
    assert!(refused("add failure Jam to Mill 1 availability 90% repair soon").contains("isn't a repair time"));
    assert!(refused("add failure Jam to Mill 1 availability 90% repair 1:00 between weibull").contains("isn't a time between failures"));
    assert!(refused("add failure Jam to Mill 1 every 8h repair 1:00 between constant").contains("every"));
    assert!(refused("add failure Jam to Mill 1 every soon repair 1:00").contains("isn't a time between failures"));
    assert!(refused("rename failure Jam of Mill 1").contains("write it as rename failure"));
}

#[test]
fn add_failure_can_name_its_time_basis() {
    let setup = Setup::new("add-failure-basis");
    // The window's rule, refusing a result with a problem it didn't have (spec issue 353, PR E4).
    setup.catalogue.set_no_new_problems(true);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "add failure Wear to Mill 1 availability 90% repair 1:00 on processing time; add failure Jam to Mill 1 availability 95% repair 0:20 on working" }));
    let list = failures_of(&setup, "Mill 1")["value"].clone();
    assert_eq!((list[0]["time_basis"].as_str(), list[1]["time_basis"].as_str()), (Some("processing"), Some("working")));
    let drain = setup.err("run_commands", json!({ "path": "line.json", "commands": "add failure Belt to Out availability 90% repair 1:00 on processing time" }));
    assert!(drain["problems"][0]["message"].as_str().unwrap().contains("no processing time"), "{drain}");
    assert!(refused("add failure X to Mill 1 availability 90% repair 1:00 on calendar time").contains("isn't a time basis"));
}

/// The line with MU classes Frame and Tote, for process-time lines.
fn with_frames() -> crabsim_model::Model {
    let mut text: Value = serde_json::from_str(LINE).unwrap();
    let classes = text["classes"].as_array_mut().unwrap();
    classes.push(json!({ "name": "Frame", "parent": "MU", "attributes": { "length": 1.2 } }));
    classes.push(json!({ "name": "Tote", "parent": "MU" }));
    crabsim_model::load(&text.to_string()).unwrap()
}

fn changes_in(line: &str, model: &crabsim_model::Model) -> Vec<Value> {
    match parse(line, model, &Context::default()) {
        Ok(Parsed::Changes(planned)) => planned.into_iter().flat_map(|command| command.changes).collect(),
        other => panic!("{line}: {other:?}"),
    }
}

fn set_process_time(target: Value, value: Value) -> Vec<Value> {
    vec![json!({ "change": "set_attribute", "target": target, "attribute": "process_time", "value": value })]
}

#[test]
fn process_time_lines_are_written_in_the_command_language() {
    let model = with_frames();
    // Lines between `|`, the target's own time now their default unless `default` gives one.
    assert_eq!(
        changes_in("set Mill 1.process_time when class = Frame then 30s | otherwise default", &model),
        set_process_time(json!({ "instance": "Mill 1" }), json!({ "rules": ["when class = Frame then 30s", "otherwise default"], "default": "00:00:45" })),
        "Mill 1's own time, inherited from Mill"
    );
    assert_eq!(
        changes_in("set Mill 1.proc when class = Frame, Tote then 1:00 | default 20s", &model),
        set_process_time(json!({ "instance": "Mill 1" }), json!({ "rules": ["when class = Frame, Tote then 1:00"], "default": "20s" }))
    );
    assert_eq!(
        changes_in("set Mill.process_time when step = Mill 2 then 50s", &model),
        set_process_time(json!({ "class": "Mill" }), json!({ "rules": ["when step = Mill 2 then 50s"], "default": "00:00:45" })),
        "on a class"
    );
    // A time alone stays a time, and JSON is read as JSON.
    assert_eq!(changes_in("set Mill 1.process_time 20s", &model), set_process_time(json!({ "instance": "Mill 1" }), json!("20s")));
    let json = json!({ "rules": ["otherwise 10s"], "default": "5s" });
    assert_eq!(changes_in(&format!("set Mill 1.process_time {json}"), &model), set_process_time(json!({ "instance": "Mill 1" }), json));

    // What doesn't read is refused, naming the line by its place.
    let refused = |line: &str| parse(line, &model, &Context::default()).expect_err(line);
    let soon = refused("set Mill 1.process_time when class = Frame then 30s | when class = Tote then soon");
    assert!(soon.contains("line 2 (`when class = Tote then soon`)") && soon.contains("isn't a time"), "{soon}");
    assert!(refused("set Mill 1.process_time when class = Frame then 30s | default 1s | default 2s").contains("one `default`"));
    assert!(refused("set Mill 1.process_time when class = Frame then 30s | default").contains("default 20s"));
    assert!(refused("set Mill 1.process_time default 20s").contains("write a line"));
}

#[test]
fn run_commands_saves_process_time_lines_keeping_the_stations_own_time() {
    let setup = Setup::new("process-time-lines");
    // The window's rule, refusing a result with a problem it didn't have (spec issue 353, PR E4).
    setup.catalogue.set_no_new_problems(true);
    let model = with_frames();
    setup.ok("write_model", json!({ "path": "line.json", "text": model.save() }));
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Mill 1.process_time when class = Frame then 30s | default 20s" }));
    // New lines keep the own time the Station has now, its lines' default.
    setup.ok("run_commands", json!({ "path": "line.json", "commands": "set Mill 1.process_time when class = Tote then 10s | otherwise default" }));
    let saved = crabsim_model::load(&setup.folder.read("line.json")).unwrap();
    let mill = saved.resolve(saved.instances.iter().position(|instance| instance.name == "Mill 1").unwrap()).unwrap();
    assert_eq!(mill.attributes.process_time_rules, Some(vec!["when class = Tote then 10s".to_string(), "otherwise default".to_string()]));
    assert_eq!(mill.attributes.process_time, Some(crabsim::SimTime::from_secs(20)));
    let refused = setup.err("run_commands", json!({ "path": "line.json", "commands": "set Mill 1.process_time when class = Nothing then 10s" }));
    assert!(refused["problems"].to_string().contains("`Nothing` isn't an MU class"), "the model's own check: {refused}");
}

#[test]
fn completion_offers_the_words_of_process_time_lines() {
    let model = with_frames();
    let offered = |typed: &str| complete(typed, &model, &[]);
    let offers = |typed: &str, wanted: &str| {
        let offered = offered(typed);
        assert!(offered.contains(&wanted.to_string()), "{typed:?} should offer {wanted:?}: {offered:?}");
    };
    offers("set Mill 1.process_time ", "set Mill 1.process_time when ");
    offers("set Mill 1.process_time w", "set Mill 1.process_time when ");
    offers("set Mill 1.process_time o", "set Mill 1.process_time otherwise ");
    offers("set Mill 1.process_time when cl", "set Mill 1.process_time when class = ");
    offers("set Mill 1.process_time when class = F", "set Mill 1.process_time when class = Frame ");
    offers("set Mill 1.process_time when class = Frame, T", "set Mill 1.process_time when class = Frame, Tote ");
    offers("set Mill 1.process_time when step = Mill", "set Mill 1.process_time when step = Mill 2 ");
    assert!(!offered("set Mill 1.process_time when step = ").iter().any(|line| line.ends_with("Frame ")), "a step names no MU class");
    offers("set Mill 1.process_time when Mi", "set Mill 1.process_time when Mill 2.");
    offers("set Mill 1.process_time when Mill 2.wor", "set Mill 1.process_time when Mill 2.working_share ");
    offers("set Mill 1.process_time when Mill 2.st", "set Mill 1.process_time when Mill 2.state now = ");
    offers("set Mill 1.process_time when Mill 2.state now = b", "set Mill 1.process_time when Mill 2.state now = busy ");
    offers("set Mill 1.process_time when Mill 2.working_share ", "set Mill 1.process_time when Mill 2.working_share since start ");
    offers("set Mill 1.process_time when Mill 2.working_share l", "set Mill 1.process_time when Mill 2.working_share last ");
    offers("set Mill 1.process_time when class = Frame t", "set Mill 1.process_time when class = Frame then ");
    offers("set Mill 1.process_time when class = Frame a", "set Mill 1.process_time when class = Frame and ");
    offers("set Mill 1.process_time when class = Frame then d", "set Mill 1.process_time when class = Frame then default ");
    offers("set Mill 1.process_time when class = Frame then 30s | ", "set Mill 1.process_time when class = Frame then 30s | default ");
    offers("set Mill 1.process_time when class = Frame then 30s | o", "set Mill 1.process_time when class = Frame then 30s | otherwise ");
}

#[test]
fn an_instance_of_a_class_in_a_folder_takes_the_class_s_own_name() {
    // ADR 0040: `/` can't be in an instance's name, so `Machining/Lathe` places "Lathe 1".
    let line = changes("derive Mill as Machining/Lathe; add Machining/Lathe; add Machining/Lathe", &Context::default());
    assert_eq!(line[1]["name"], json!("Lathe 1"));
    assert_eq!(line[1]["class"], json!("Machining/Lathe"));
    assert_eq!(line[2]["name"], json!("Lathe 2"));
    assert_eq!(changes("class rename Mill to Machining/Mill", &Context::default()), vec![json!({ "change": "rename_class", "name": "Mill", "to": "Machining/Mill" })]);
}
