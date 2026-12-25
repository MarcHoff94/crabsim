//! Layout rules through the operations (ADR 0046, spec issue 416, PR L8), through
//! `call(name, JSON)`: writing them without scenarios, their verdicts after a change and in the
//! status, what an agent is refused once one is agreed, and the layout kept from agents.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Catalogue, ErrorKind, OperationError, Settings, Source};
use serde_json::{json, Value};

const HALL: &str = "layouts/hall 3.json";
const DXF: &str = "  0\nSECTION\n  2\nHEADER\n  0\nENDSEC\n  0\nEOF\n";

/// A user and an agent on `line.json`: In, a straight conveyor Belt, the Station Press and Out, in
/// `hall 3`, whose pillar stands at (20, 0), clear of them all, with these rules agreed.
struct Both {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

fn line(rules: &[&str]) -> Value {
    let agreed: Vec<Value> = rules.iter().enumerate().map(|(at, text)| json!({ "id": format!("e{}", at + 1), "text": text })).collect();
    json!({
        "format_version": 5,
        "layout": { "name": "hall 3" },
        "classes": [{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "60", "mu_class": "Pallet" } },
            { "name": "Belt", "class": "Conveyor", "position": { "x": 3, "y": 0 }, "attributes": { "path": [{ "straight": 4 }] } },
            { "name": "Press", "class": "Station", "position": { "x": 10, "y": 0 } },
            { "name": "Out", "class": "Drain", "position": { "x": 14, "y": 0 } }
        ],
        "connections": [
            { "from": "In", "to": "Belt", "exit": 1, "entrance": 1 },
            { "from": "Belt", "to": "Press", "exit": 1, "entrance": 1 },
            { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": agreed,
        "scenarios": [{ "name": "Normal" }]
    })
}

impl Both {
    fn new(name: &str, rules: &[&str]) -> Both {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.set_take_over(true);
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.set_client_name("test-harness");
        let both = Both { folder, user, agent };
        both.folder.write("layouts/drawings/hall.dxf", DXF);
        both.user("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf" }], "hall": { "outline": [[-5, -10], [45, -10], [45, 10], [-5, 10]], "pillars": [{ "size": [0.6, 0.6], "at": [20, 0] }] } }));
        both.user("write_model", json!({ "path": "line.json", "text": line(rules).to_string() }));
        for path in ["line.json", HALL] {
            both.agent.call("claim_model", json!({ "path": path, "goal": "fit the hall", "doing": "the line" })).unwrap();
        }
        both
    }

    fn user(&self, name: &str, input: Value) -> Value {
        let output = self.user.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input}: {error}"));
        assert_fits_its_schema(&self.user, name, &output);
        output
    }

    fn agent(&self, name: &str, input: Value) -> Value {
        let output = self.agents(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input}: {error}"));
        assert_fits_its_schema(&self.agent, name, &output);
        output
    }

    /// The agent's call, which reads the model first, as an agent does after the user's change.
    fn agents(&self, name: &str, input: Value) -> Result<Value, OperationError> {
        let _ = self.agent.call("read_model", json!({ "path": "line.json" }));
        self.agent.call(name, input)
    }

    /// The agent's call refused as against what the user agreed, which leaves both files alone.
    fn refused(&self, name: &str, input: Value) -> String {
        let files = || (self.folder.read("line.json"), self.folder.read(HALL));
        let before = files();
        let error = self.agents(name, input.clone()).err().unwrap_or_else(|| panic!("{name} {input} should be refused"));
        assert_eq!(error.kind, ErrorKind::Agreed, "{name}: {error}");
        assert_eq!(files(), before, "{name}");
        error.message
    }

    fn status(&self) -> Value {
        let status = self.user("get_status", json!({ "path": "line.json", "full": true }));
        assert_eq!(status["path"], "line.json");
        status
    }

    fn rule(&self, id: &str) -> Value {
        let status = self.status();
        status["expectations"].as_array().unwrap().iter().find(|line| line["id"] == id).unwrap_or_else(|| panic!("no {id} in {status:#}")).clone()
    }
}

/// The input of set_instance_values setting one attribute of one instance.
fn set(name: &str, attribute: &str, value: Value) -> Value {
    json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] })
}

fn bend() -> Value {
    set("Belt", "path", json!([{ "straight": 4 }, { "arc": { "radius": 1.5, "angle": 90 } }]))
}

fn pallet(length: f64) -> Value {
    json!({ "path": "line.json", "values": [{ "name": "Pallet", "attribute": "length", "value": length }] })
}

#[test]
fn a_layout_rule_is_written_without_scenarios_by_the_user_and_proposed_by_an_agent() {
    let both = Both::new("rules-written", &[]);
    both.user("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "model.curves=0" }, { "text": "model.throughput_per_hour since start >= 50/h", "scenarios": ["Normal"] }] }));
    let refused = both.user.call("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "model.overlaps = 0", "scenarios": ["Normal"] }] })).unwrap_err();
    assert!(refused.message.contains("counts in no scenario: leave `scenarios` out"), "{refused}");
    // A line about a run turned into a rule counts nowhere any more, and back it needs a scenario.
    both.user("set_expectation", json!({ "path": "line.json", "id": "e2", "text": "model.overlaps = 0" }));
    let refused = both.user.call("set_expectation", json!({ "path": "line.json", "id": "e2", "text": "model.throughput_per_hour since start >= 50/h" })).unwrap_err();
    assert!(refused.message.contains("name those the new line counts in"), "{refused}");

    both.agent("add_request", json!({ "path": "line.json", "words": "pallets are 1.2 long", "restatement": "Every Pallet is 1.2 m long, the line at most 20 m", "drafts": [{ "text": "Pallet.length = 1.2 m" }, { "text": "model.floor_length_m <= 20 m" }] }));
    both.agent("add_draft", json!({ "path": "line.json", "request": "r1", "draft": { "replaces": "e1", "text": "model.curves <= 1" } }));
    let refused = both.agents("add_draft", json!({ "path": "line.json", "request": "r1", "draft": { "text": "model.collisions = 0", "scenarios": ["Normal"] } })).unwrap_err();
    assert!(refused.message.contains("leave `scenarios` out"), "{refused}");
    let drafts = both.status()["requests"][0]["drafts"].clone();
    let verdicts: Vec<(&str, &str)> = drafts.as_array().unwrap().iter().map(|draft| (draft["text"].as_str().unwrap(), draft["verdict"].as_str().unwrap())).collect();
    assert_eq!(verdicts, [("Pallet.length = 1.2 m", "met"), ("model.floor_length_m <= 20 m", "met"), ("model.curves <= 1", "met")], "a draft is judged before it is answered");

    both.user("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" }));
    let model: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    let lines = model["expectations"].as_array().unwrap();
    assert_eq!(lines.len(), 4, "{lines:#?}");
    assert!(lines.iter().all(|line| line.get("scenarios").is_none()), "{lines:#?}");
    // An agent asked to write an agreed rule is shown the request that proposes it.
    let refused = both.agents("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "model.collisions = 0" }] })).unwrap_err();
    assert!(!refused.message.contains("\"scenarios\""), "{refused}");
}

#[test]
fn the_status_gives_every_rules_verdict_and_never_calls_a_model_done_that_breaks_one() {
    let both = Both::new("rules-status", &["model.curves = 0", "model.out_of_place = 0", "Pallet.length = 1.2 m"]);
    let status = both.status();
    assert_eq!((&status["summary"], &status["next_step"]["kind"]), (&json!("3 of 3 layout rules met"), &json!("done")), "{status:#}");
    assert_eq!(status["next"], "nothing: every agreed expectation is met");
    let rule = both.rule("e3");
    assert_eq!((&rule["verdict"], &rule["current"], &rule["layout_rule"]["found"], &rule["scenarios"]), (&json!("met"), &json!(true), &json!("1.2 m"), &json!([])), "{rule}");

    // Written by hand against it: a rule nothing looked at said nothing until now.
    let mut by_hand = line(&["model.curves = 0", "model.out_of_place = 0", "Pallet.length = 1.2 m"]);
    by_hand["instances"][2]["position"]["x"] = json!(20);
    by_hand["classes"][0]["attributes"]["length"] = json!(1.8);
    both.folder.write("line.json", &by_hand.to_string());
    let status = both.status();
    assert_eq!((&status["summary"], &status["next_step"]["kind"], &status["next_step"]["lines"]), (&json!("1 of 3 layout rules met"), &json!("layout_rules"), &json!(["e2", "e3"])), "{status:#}");
    let next = status["next"].as_str().unwrap();
    assert!(next.contains("until the layout rules e2, e3 are met") && next.contains("Press"), "{next}");
    let rule = both.rule("e2");
    assert_eq!((&rule["verdict"], &rule["layout_rule"]["found"]), (&json!("not_met"), &json!("1")), "{rule}");
    assert!(rule["layout_rule"]["why"].as_str().unwrap().contains("Press"), "{rule}");
    // In one line, as an agent reads them.
    let folded = both.user("get_status", json!({ "path": "line.json" })).to_string();
    assert!(folded.contains("layout rule"), "{folded}");

    // The layout's file changes without the model's: the verdict follows it.
    both.user("adopt_model", json!({ "path": "line.json" }));
    both.user("set_layout", json!({ "path": HALL, "hall": { "pillars": [] } }));
    assert_eq!(both.rule("e2")["verdict"], "met");
    // Without a hall it can't be told, which isn't met either.
    both.user("use_layout", json!({ "path": "line.json", "layout": "" }));
    let rule = both.rule("e2");
    assert!(rule["verdict"] != "met" && rule["layout_rule"].get("found").is_none() && rule["layout_rule"]["why"].is_string(), "{rule}");
    // A model with a problem is judged only once it is mended.
    both.agent("add_instances", json!({ "path": "line.json", "instances": [{ "name": "Loose", "class": "Station" }], }));
    let mut broken: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    broken["instances"][0]["attributes"]["interval"] = json!("soon");
    both.folder.write("line.json", &broken.to_string());
    let status = both.status();
    assert_eq!((&status["valid"], &status["summary"], &status["next_step"]["kind"]), (&json!(false), &json!("0 of 3 layout rules met"), &json!("fix_problems")), "{status:#}");
    assert_eq!(both.rule("e1").get("verdict").filter(|verdict| !verdict.is_null()), None);
}

#[test]
fn a_change_answers_the_agreed_rules_the_model_doesnt_meet_after_it() {
    let both = Both::new("rules-answered", &["model.out_of_place = 0", "model.floor_length_m <= 20 m"]);
    let move_press = |x: f64| json!({ "path": "line.json", "moves": [{ "name": "Press", "position": { "x": x, "y": 0 } }] });
    assert_eq!(both.agent("move_instances", move_press(10.5)).get("layout_rules"), None);
    // Where objects stand is judged only: a line on its way through the hall may break it.
    let moved = both.agent("move_instances", move_press(20.0));
    let told = moved["layout_rules"].as_array().unwrap_or_else(|| panic!("{moved}"));
    assert_eq!(told.len(), 2, "{moved}");
    assert!(told[0].as_str().unwrap().starts_with("e1 `model.out_of_place = 0` isn't met, found 1: "), "{moved}");
    // As a whole file too, and to the user as well.
    let text = both.folder.read("line.json");
    let written = both.user("write_model", json!({ "path": "line.json", "text": text, "overwrite": true }));
    assert_eq!(written["layout_rules"].as_array().map(Vec::len), Some(2), "{written}");
}

#[test]
fn an_agent_is_refused_a_curve_or_an_mu_size_against_an_agreed_rule() {
    let both = Both::new("rules-refused", &["model.curves = 0", "Pallet.length = 1.2 m"]);
    let said = both.refused("set_instance_values", bend());
    assert!(said.contains("e1 `model.curves = 0`") && said.contains("Belt") && said.contains("add_request"), "{said}");
    let said = both.refused("set_class_values", pallet(1.8));
    assert!(said.contains("e2 `Pallet.length = 1.2 m`") && said.contains("1.8 m"), "{said}");
    // What a Source gives its MUs counts too, and so does a class derived from it.
    both.refused("set_instance_values", set("In", "mu_values", json!({ "length": 0.6 })));
    both.refused("add_classes", json!({ "path": "line.json", "classes": [{ "name": "Half pallet", "parent": "Pallet", "attributes": { "length": 0.6 } }] }));
    // A batch names the change that does it.
    let said = both.refused("run_commands", json!({ "path": "line.json", "commands": "move Press to 11 0; set Belt.path 4, arc 1.5 90; move Out to 15 0" }));
    assert!(said.contains("set Belt.path") || said.contains('2'), "{said}");
    // The whole file, the way around the operations.
    let mut whole: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    whole["classes"][0]["attributes"]["length"] = json!(1.8);
    both.refused("write_model", json!({ "path": "line.json", "text": whole.to_string(), "overwrite": true }));

    // A width no rule speaks of, and a longer belt, go through.
    both.agent("set_class_values", json!({ "path": "line.json", "values": [{ "name": "Pallet", "attribute": "width", "value": 1.0 }] }));
    both.agent("set_instance_values", set("Belt", "path", json!([{ "straight": 5 }])));

    // The user may break any, which shows; an agent then may not make it worse, but better.
    let answer = both.user("set_instance_values", bend());
    assert_eq!(answer["layout_rules"].as_array().map(Vec::len), Some(1), "{answer}");
    both.agent("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": 15, "y": 0 } }] }));
    let said = both.refused("set_instance_values", set("Belt", "path", json!([{ "arc": { "radius": 1.5, "angle": 90 } }, { "straight": 1 }, { "arc": { "radius": 1.5, "angle": -90 } }])));
    assert!(said.contains("model.curves"), "{said}");
    both.agent("set_instance_values", set("Belt", "path", json!([{ "straight": 4 }])));
    assert_eq!(both.rule("e1")["verdict"], "met");
    // Nor may it bring the curve back out of the history.
    both.refused("undo_model", json!({ "path": "line.json" }));
}

#[test]
fn an_agent_is_held_to_its_rules_on_a_model_with_problems_too() {
    let both = Both::new("rules-problems", &["model.curves = 0", "Pallet.length = 1.2 m"]);
    // An agent may save a model with problems, which are judged as far as they read.
    let saved = both.agent("set_instance_values", set("Press", "capacity", json!(0)));
    assert_eq!((&saved["valid"], saved.get("layout_rules")), (&json!(false), None), "{saved}");
    both.refused("set_instance_values", bend());
    both.refused("set_class_values", pallet(1.8));
    both.agent("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": 15, "y": 0 } }] }));
    // Written by hand with a curve in it and a problem: adopting it would be the agent's change.
    let mut by_hand = line(&["model.curves = 0", "Pallet.length = 1.2 m"]);
    by_hand["instances"][1]["attributes"]["path"] = json!([{ "arc": { "radius": 1.5, "angle": 90 } }]);
    both.folder.write("line.json", &by_hand.to_string());
    both.refused("adopt_model", json!({ "path": "line.json" }));
    both.user("adopt_model", json!({ "path": "line.json" }));
    assert_eq!(both.rule("e1")["verdict"], "not_met");
}

#[test]
fn an_agreed_rule_follows_its_mu_class_and_is_otherwise_kept_from_agents() {
    let both = Both::new("rules-renamed", &["Pallet.length = 1.2 m"]);
    both.agent("rename_class", json!({ "path": "line.json", "name": "Pallet", "to": "Euro pallet" }));
    assert_eq!(both.rule("e1")["text"], "Euro pallet.length = 1.2 m");
    let mut whole: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    whole["expectations"][0]["text"] = json!("Euro pallet.length = 1.8 m");
    let said = both.refused("write_model", json!({ "path": "line.json", "text": whole.to_string(), "overwrite": true }));
    assert!(said.contains("changes the agreed expectation `e1`"), "{said}");
}

#[test]
fn once_a_rule_is_agreed_an_agent_leaves_the_hall_and_the_models_place_in_it_alone() {
    let both = Both::new("rules-hall", &["model.out_of_place = 0"]);
    both.agent("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Press", "position": { "x": 20, "y": 0 } }] }));
    // Moving the pillar instead of the station is what this is about.
    let said = both.refused("set_layout", json!({ "path": HALL, "hall": { "pillars": [{ "size": [0.6, 0.6], "at": [30, 0] }] } }));
    assert!(said.contains("`line.json` stands in the layout") && said.contains("copy_model"), "{said}");
    both.refused("set_layout", json!({ "path": HALL, "remove_drawings": ["hall.dxf"] }));
    both.refused("use_layout", json!({ "path": "line.json", "layout": "hall 3", "position": { "x": 10, "y": 0 } }));
    both.refused("use_layout", json!({ "path": "line.json", "layout": "" }));
    let mut whole: Value = serde_json::from_str(&both.folder.read("line.json")).unwrap();
    whole["layout"]["position"] = json!({ "x": 10, "y": 0 });
    both.refused("write_model", json!({ "path": "line.json", "text": whole.to_string(), "overwrite": true }));

    // A layout of its own is the proposal, which the user has the model stand in.
    both.agent("copy_model", json!({ "from": HALL, "to": "layouts/hall 3 wider.json" }));
    both.agents("claim_model", json!({ "path": "layouts/hall 3 wider.json", "goal": "propose a hall", "doing": "the pillars" })).unwrap();
    both.agent("set_layout", json!({ "path": "layouts/hall 3 wider.json", "hall": { "pillars": [{ "size": [0.6, 0.6], "at": [30, 0] }] } }));
    // The DXF both show is no way around it either.
    both.folder.write(".crabsim/drafts/test-harness/new/hall.dxf", &DXF.replace("HEADER", "TABLES"));
    for path in ["layouts/hall 3 wider.json", HALL] {
        let said = both.refused("set_layout", json!({ "path": path, "drawings": [{ "file": "hall.dxf", "from": "new/hall.dxf", "replace": true }] }));
        assert!(said.contains("replace `hall.dxf`, which the layout `layouts/hall 3.json` shows"), "{said}");
    }
    assert_eq!(both.folder.read("layouts/drawings/hall.dxf"), DXF);
    both.user("use_layout", json!({ "path": "line.json", "layout": "hall 3 wider" }));
    assert_eq!(both.rule("e1")["verdict"], "met");

    // The user changes any layout, and an agent one that nothing agreed is judged against.
    both.user("set_layout", json!({ "path": HALL, "hall": { "wall_height": 6 } }));
    both.agents("get_layouts", json!({ "path": HALL })).unwrap();
    both.agent("set_layout", json!({ "path": HALL, "hall": { "wall_height": 8 } }));
}

#[test]
fn a_hall_kept_from_agents_isnt_changed_through_its_history_or_by_hand() {
    let both = Both::new("rules-hall-history", &[]);
    both.agent("set_layout", json!({ "path": HALL, "hall": { "wall_height": 6 } }));
    both.user("add_expectations", json!({ "path": "line.json", "expectations": [{ "text": "model.out_of_place = 0" }] }));
    both.refused("undo_model", json!({ "path": HALL }));
    let text = both.folder.read(HALL).replace("20.0", "30.0");
    both.folder.write(HALL, &text);
    both.refused("adopt_model", json!({ "path": HALL }));
    // Without a rule agreed the agent may.
    both.user("remove_expectations", json!({ "path": "line.json", "ids": ["e1"] }));
    both.agent("adopt_model", json!({ "path": HALL }));
}

#[test]
fn an_agent_may_still_draw_the_first_hall_and_put_a_model_in_one() {
    let both = Both::new("rules-first-hall", &["model.out_of_place = 0"]);
    both.user("use_layout", json!({ "path": "line.json", "layout": "" }));
    both.agent("claim_model", json!({ "path": "layouts/new.json", "goal": "draw the hall", "doing": "its outline" }));
    both.agent("set_layout", json!({ "path": "layouts/new.json", "description": "the new hall" }));
    both.agent("use_layout", json!({ "path": "line.json", "layout": "new" }));
    // Nothing is judged against it yet, so filling it in and placing the model is still open.
    both.agent("use_layout", json!({ "path": "line.json", "layout": "new", "position": { "x": 2, "y": 0 } }));
    both.agent("set_layout", json!({ "path": "layouts/new.json", "hall": { "outline": [[-5, -10], [45, -10], [45, 10], [-5, 10]] } }));
    let said = both.agents("set_layout", json!({ "path": "layouts/new.json", "hall": { "outline": [[-5, -10], [95, -10], [95, 10], [-5, 10]] } })).unwrap_err();
    assert_eq!(said.kind, ErrorKind::Agreed, "{said}");
}

#[test]
fn the_figures_and_forms_of_layout_rules_can_be_looked_up() {
    let both = Both::new("rules-looked-up", &[]);
    let figures = both.agent("list_figures", json!({ "of": "layout" }));
    let names: Vec<&str> = figures["figures"].as_array().unwrap().iter().map(|figure| figure["name"].as_str().unwrap()).collect();
    for name in ["floor_space_m2", "curves", "overlaps", "collisions", "out_of_place", "length", "width"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    let syntax = both.agent("syntax", json!({ "kind": "layout_rule" }));
    assert!(syntax.to_string().contains("Pallet.length = 1.8 m"), "{syntax}");
}
