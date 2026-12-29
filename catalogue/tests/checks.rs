//! The table of checks (ADR 0048, spec issue 475): what a file is checked for by the purpose of
//! the change, as the user and as an agent. `Purpose::checks` in `catalogue/src/checks.rs` is the
//! table itself; here each of its cells is tried through the operations.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

const HALL: &str = "layouts/hall 3.json";
const DXF: &str = "  0\nSECTION\n  2\nHEADER\n  0\nENDSEC\n  0\nEOF\n";

/// What a model may not become.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    /// An agreed line says something else.
    Agreed,
    /// A curve against an agreed layout rule.
    LayoutRule,
    /// A connection out of a Drain.
    NeverRight,
    /// A process time that is a truth value.
    WrongType,
    /// A scenario that gives the user's own attribute `wear`, a Share, a text.
    InScenario,
}

use Fault::{Agreed, InScenario, LayoutRule, NeverRight, WrongType};

const FAULTS: [Fault; 5] = [Agreed, LayoutRule, NeverRight, WrongType, InScenario];

fn good() -> Value {
    json!({
        "format_version": 5,
        "layout": { "name": "hall 3" },
        "classes": [{ "name": "Worn", "parent": "Station", "attributes": { "own_attributes": { "wear": { "type": "Share", "default": "0%" } } } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "60" } },
            { "name": "Belt", "class": "Conveyor", "position": { "x": 3, "y": 0 }, "attributes": { "path": [{ "straight": 4 }] } },
            { "name": "Press", "class": "Worn", "position": { "x": 10, "y": 0 } },
            { "name": "Out", "class": "Drain", "position": { "x": 14, "y": 0 } }
        ],
        "connections": [
            { "from": "In", "to": "Belt", "exit": 1, "entrance": 1 },
            { "from": "Belt", "to": "Press", "exit": 1, "entrance": 1 },
            { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": [
            { "id": "straight", "text": "model.curves = 0" },
            { "id": "enough", "text": "Press.working_share since start >= 10%", "scenarios": ["Normal"] }
        ],
        "scenarios": [{ "name": "Normal" }]
    })
}

fn curve() -> Value {
    json!([{ "straight": 4 }, { "arc": { "radius": 1.5, "angle": 90 } }])
}

fn worn() -> Value {
    json!([{ "classes": ["Worn"], "attribute": "wear", "value": "soon" }])
}

/// The model with the fault in it.
fn with(fault: Fault) -> Value {
    let mut model = good();
    match fault {
        Agreed => model["expectations"][1]["text"] = json!("Press.working_share since start >= 1%"),
        LayoutRule => model["instances"][1]["attributes"]["path"] = curve(),
        NeverRight => model["connections"].as_array_mut().unwrap().push(json!({ "from": "Out", "to": "Press", "exit": 1, "entrance": 2 })),
        WrongType => model["instances"][2]["attributes"] = json!({ "process_time": true }),
        // In a request, since an agent changes no scenario but there.
        InScenario => model["requests"] = json!([{ "id": "r1", "agent": "test-harness", "reason": "worn", "state": "waiting", "scenarios": [{ "name": "Worn", "changes": worn() }] }]),
    }
    model
}

/// A user and an agent on a models folder.
struct Both {
    folder: TempFolder,
    user: Catalogue,
    agent: Catalogue,
}

impl Both {
    /// `line.json` as `model`, last changed by crabsim, and the agent holding it.
    fn on(name: &str, model: &Value) -> Both {
        let folder = TempFolder::new(name);
        let user = Catalogue::open(Settings::new(&folder.path, Source::Cli)).unwrap();
        user.set_take_over(true);
        let agent = Catalogue::open(Settings::new(&folder.path, Source::Mcp)).unwrap();
        agent.set_client_name("test-harness");
        folder.write("layouts/drawings/hall.dxf", DXF);
        user.call("set_layout", json!({ "path": HALL, "drawings": [{ "file": "hall.dxf" }], "hall": { "outline": [[-5, -10], [45, -10], [45, 10], [-5, 10]] } })).unwrap();
        folder.write("line.json", &model.to_string());
        user.call("adopt_model", json!({ "path": "line.json" })).unwrap();
        for path in ["line.json", HALL] {
            agent.call("claim_model", json!({ "path": path, "goal": "the table", "doing": "a cell of it" })).unwrap();
        }
        Both { folder, user, agent }
    }

    fn who(&self, agent: bool) -> &Catalogue {
        if agent { &self.agent } else { &self.user }
    }
}

/// Which faults a change of one purpose is refused for, as `who` makes it by `change`, which gives
/// whether it was let through. A refused one leaves the file alone.
fn refused(purpose: &str, start: impl Fn(Fault) -> Value, change: impl Fn(&Both, &Catalogue, Fault) -> bool) -> [Vec<Fault>; 2] {
    [false, true].map(|agent| {
        let mut refused = Vec::new();
        for fault in FAULTS {
            let both = Both::on(&format!("checks-{purpose}-{fault:?}-{agent}").to_lowercase(), &start(fault));
            if !change(&both, both.who(agent), fault) {
                refused.push(fault);
            }
        }
        refused
    })
}

/// Calls the operation, giving whether it was let through; refused, no file changed.
fn call(both: &Both, who: &Catalogue, name: &str, input: Value) -> bool {
    let files = || (both.folder.read("line.json"), both.folder.read(HALL));
    let before = files();
    let done = who.call(name, input);
    if done.is_err() {
        assert_eq!(files(), before, "{name}");
    }
    done.is_ok()
}

#[test]
fn a_model_written_whole_or_changed_is_held_to_every_check_and_the_user_to_what_is_never_right() {
    let everyones = vec![NeverRight, WrongType, InScenario];
    let written = refused("write", |_| good(), |both, who, fault| call(both, who, "write_model", json!({ "path": "line.json", "text": with(fault).to_string(), "overwrite": true })));
    assert_eq!(written, [everyones.clone(), FAULTS.to_vec()]);
    let changed = refused(
        "change",
        |_| good(),
        |both, who, fault| {
            let set = |name: &str, attribute: &str, value: Value| ("set_instance_values", json!({ "path": "line.json", "values": [{ "name": name, "attribute": attribute, "value": value }] }));
            let (name, input) = match fault {
                // An agent has no operation for the agreed lines, but it can take away what one is about.
                Agreed => ("remove_instances", json!({ "path": "line.json", "names": ["Press"] })),
                LayoutRule => set("Belt", "path", curve()),
                NeverRight => ("connect", json!({ "path": "line.json", "connections": [{ "from": "Out", "to": "Press" }] })),
                WrongType => set("Press", "process_time", json!(true)),
                InScenario => ("add_request", json!({ "path": "line.json", "reason": "worn", "scenarios": [{ "name": "Worn", "changes": worn() }] })),
            };
            call(both, who, name, input)
        },
    );
    assert_eq!(changed, [everyones, FAULTS.to_vec()]);
}

#[test]
fn an_agent_adopts_a_value_of_the_wrong_type_on_purpose_but_nothing_agreed_or_never_right() {
    let adopted = refused("adopt", |_| good(), |both, who, fault| {
        // What crabsim last saved is known once it changed the file.
        both.user.call("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": 15, "y": 0 } }] })).unwrap();
        both.folder.write("line.json", &with(fault).to_string());
        call(both, who, "adopt_model", json!({ "path": "line.json" }))
    });
    assert_eq!(adopted, [vec![], vec![Agreed, LayoutRule, NeverRight]]);
}

#[test]
fn an_undo_is_held_only_to_what_the_user_agreed() {
    let undone = refused("undo", with, |both, who, fault| {
        let _ = both.agent.call("read_model", json!({ "path": "line.json" }));
        // An agent's own step never touches an agreed line but by a rename, which the line
        // follows both ways.
        let agreed = fault == Agreed;
        let mended = if agreed { with(fault) } else { good() };
        let text = mended.to_string().replace("\"x\":14", "\"x\":16");
        who.call("write_model", json!({ "path": "line.json", "text": text, "overwrite": true })).unwrap();
        call(both, who, "undo_model", json!({ "path": "line.json" }))
    });
    assert_eq!(undone, [vec![], vec![LayoutRule]]);
}

#[test]
fn an_agent_leaves_a_hall_agreed_rules_are_judged_in_alone_and_deletes_nothing_agreed() {
    for agent in [false, true] {
        let mut model = good();
        model["expectations"][0]["text"] = json!("model.out_of_place = 0");
        let both = Both::on(&format!("checks-layout-{agent}"), &model);
        let who = both.who(agent);
        assert_eq!(call(&both, who, "set_layout", json!({ "path": HALL, "hall": { "wall_height": 6 } })), !agent);
        assert_eq!(call(&both, who, "delete_model", json!({ "path": "line.json" })), !agent);
    }
}

#[test]
fn a_copy_and_the_users_answer_are_held_to_nothing() {
    let copied = refused("copy", with, |both, who, _| call(both, who, "copy_model", json!({ "from": "line.json", "to": "copy.json" })));
    assert_eq!(copied, [vec![], vec![]]);
    // A request that reads can be answered whatever is wrong with the rest.
    for fault in [Agreed, LayoutRule, NeverRight, WrongType] {
        let mut model = with(fault);
        model["requests"] = json!([{ "id": "r2", "agent": "test-harness", "reason": "less", "state": "waiting", "drafts": [{ "removes": "enough" }] }]);
        let both = Both::on(&format!("checks-answer-{fault:?}").to_lowercase(), &model);
        both.user.call("answer_request", json!({ "path": "line.json", "request": "r2", "answer": "accept" })).unwrap_or_else(|error| panic!("{fault:?}: {error}"));
    }
}
