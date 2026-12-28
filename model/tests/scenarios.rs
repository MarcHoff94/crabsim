//! Scenarios in a model file (ADR 0043, spec issue 386, S1): read, checked row by row, saved
//! canonical, applied to the model, with their bounds, and older files' stages converted.

use crabsim::{Capacity, SimTime};
use crabsim_model::scenario::{WITHOUT_BREAKDOWNS, WITH_BREAKDOWNS};
use crabsim_model::schema::schema;
use crabsim_model::{fixed_form, InStage, rename_in_file, Answer, Attributes, Changeable, InScenario, Model, Problem, Renamed, RequestState, RunSettings, Scenario, Settings, TimeBetweenFailures, TimeDistribution};
use serde_json::{json, Value};

/// A line: a Source, two Presses, of which M2 has its own time and time lines, a conveyor, a
/// Buffer and a Drain, with an instance named like its class, `Source`, and one named like a class
/// it isn't of, `Press`.
fn file(scenarios: Value, expectations: Value) -> Value {
    json!({
        "format_version": 4,
        "classes": [
            { "name": "Station", "attributes": { "failures": [
                { "name": "Jam", "availability": 0.9, "repair_time": { "erlang": { "mean": "0:10:00", "k": 2 } } },
                { "name": "Tool", "stream": 7, "repair_time": { "constant": "0:20:00" }, "time_between_failures": { "normal": { "mean": "8h", "std": "1h" } } }
            ] } },
            { "name": "Press", "parent": "Station", "attributes": { "process_time": "40", "own_attributes": { "tool_wear": { "type": "Share", "default": "5%" } } } },
            { "name": "Big press", "parent": "Press" },
            { "name": "Frame", "parent": "MU" },
            { "name": "Unplaced", "parent": "Station" }
        ],
        "instances": [
            { "name": "Source", "class": "Source", "attributes": { "interval": "60", "mu_class": "Frame" } },
            { "name": "M1", "class": "Press" },
            { "name": "M2", "class": "Big press", "attributes": { "process_time": { "rules": ["when class = Frame then 30s", "when class = MU then default"], "default": "50" } } },
            { "name": "Belt", "class": "Conveyor", "attributes": { "speed": 0.8 } },
            { "name": "Press", "class": "Buffer", "attributes": { "capacity": 20, "starting_mus": 5 } },
            { "name": "Drain", "class": "Drain" }
        ],
        "connections": [
            { "from": "Source", "to": "M1", "exit": 1, "entrance": 1 },
            { "from": "M1", "to": "M2", "exit": 1, "entrance": 1 },
            { "from": "M2", "to": "Belt", "exit": 1, "entrance": 1 },
            { "from": "Belt", "to": "Press", "exit": 1, "entrance": 1 },
            { "from": "Press", "to": "Drain", "exit": 1, "entrance": 1 }
        ],
        "scenarios": scenarios,
        "expectations": expectations
    })
}

fn load(file: &Value) -> Model {
    crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The model with one scenario, `Test`, of these rows.
fn with_rows(rows: Value) -> Model {
    load(&file(json!([{ "name": "Test", "changes": rows }]), json!([])))
}

fn run(model: &Model, name: &str) -> InScenario {
    model.in_scenario(name).expect("there is such a scenario").unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The instance's resolved values once these rows are applied.
fn values(rows: Value, instance: &str) -> Attributes {
    resolved(&run(&with_rows(rows), "Test").model, instance)
}

fn resolved(model: &Model, instance: &str) -> Attributes {
    let index = model.instances.iter().position(|known| known.name == instance).unwrap();
    model.resolve(index).unwrap().attributes
}

fn written(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

/// The one problem these rows have for the model, which itself stays valid.
fn row_problem(rows: Value) -> String {
    let model = with_rows(rows);
    assert!(model.check().is_empty());
    let problems = model.scenario_problems();
    assert!(model.in_scenario("Test").unwrap().is_err());
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert_eq!(problems[0].name.as_deref(), Some("Test"));
    written(&problems).remove(0)
}

const fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

// ---------- Reading and saving ----------

fn everything() -> Value {
    let mut file = file(
        json!([
            { "name": "Without breakdowns", "length": "1d 00:00:00", "warm_up": "04:00:00", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] },
            { "name": "A bad month", "length": "20d 00:00:00", "observations": 20, "runs_by_itself": true, "changes": [
                { "classes": ["Press"], "except": { "objects": ["M1"], "classes": ["Unplaced"] }, "attribute": "availability", "profile": "Jam", "value": "94%" },
                { "objects": ["M1", "M2"], "attribute": "repair_time", "value": "+12.5%" },
                { "all": true, "except": { "classes": ["CrossConveyor"] }, "attribute": "speed", "value": "-10%" },
                { "classes": ["Conveyor"], "attribute": "gap", "value": 0.25 },
                { "classes": ["Buffer"], "attribute": "capacity", "value": "unlimited" },
                { "classes": ["Buffer"], "attribute": "starting_mus", "value": 3 },
                { "classes": ["Conveyor"], "attribute": "accumulating", "value": false },
                { "objects": ["Source"], "attribute": "mu_class", "value": "MU" },
                { "classes": ["Press"], "attribute": "tool_wear", "value": "40%" }
            ] }
        ]),
        json!([{ "id": "output", "text": "Drain.throughput_per_hour since start >= 48/h", "scenarios": ["Without breakdowns", "A bad month"], "assumptions": "two shifts" }]),
    );
    file["requests"] = json!([
        { "id": "r1", "words": "ship", "drafts": [{ "id": "old", "text": "Drain.mus_in since start >= 1", "stage": "validation", "length": "5d 00:00:00", "observations": 34 }], "state": "accepted" },
        { "id": "r2", "reason": "more orders", "agent": "claude-code",
          "scenarios": [
            { "name": "More orders", "length": "10d 00:00:00", "changes": [{ "objects": ["Source"], "attribute": "interval", "value": "-10%" }] },
            { "name": "A worse month", "observations": 30, "replaces": "A bad month" }
          ],
          "drafts": [{ "id": "more", "text": "Drain.throughput_per_hour since start >= 50/h", "scenarios": ["More orders", "A worse month"] }] },
        { "id": "r3", "reason": "not needed", "agent": "claude-code", "scenarios": [{ "removes": "A bad month" }] }
    ]);
    file
}

#[test]
fn a_file_with_scenarios_is_read_saved_canonical_and_passes_its_schema() {
    let file = everything();
    let model = load(&file);
    let bad = model.scenario("A bad month").unwrap();
    assert_eq!((bad.run.length, bad.run.warm_up, bad.run.observations, bad.runs_by_itself), (Some(secs(20 * 86_400)), None, Some(20), Some(true)));
    assert_eq!(model.expectations[0].scenarios, ["Without breakdowns", "A bad month"]);
    let saved = model.save();
    assert_eq!(load(&serde_json::from_str(&saved).unwrap()), model);
    let written: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(written["scenarios"], file["scenarios"], "as it was given, which is canonical");
    assert_eq!(written["requests"], file["requests"]);
    assert_eq!(written["expectations"], file["expectations"]);
    // In the fixed form, whatever order the keys come in.
    assert_eq!(fixed_form(written.clone()), saved);
    let turned = |value: &Value| Value::Object(value.as_object().unwrap().iter().rev().map(|(key, value)| (key.clone(), value.clone())).collect());
    let mut mixed = written.clone();
    mixed["scenarios"][1] = turned(&written["scenarios"][1]);
    mixed["scenarios"][1]["changes"][0] = turned(&written["scenarios"][1]["changes"][0]);
    mixed["requests"][1]["scenarios"][1] = turned(&written["requests"][1]["scenarios"][1]);
    assert_eq!(fixed_form(mixed), saved);
    let validator = jsonschema::validator_for(&schema()).unwrap();
    let errors: Vec<String> = validator.iter_errors(&file).map(|error| format!("{error} at {}", error.instance_path())).collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn values_are_saved_in_one_form_however_they_are_typed() {
    let one_form = |attribute: &str, typed: Value| {
        let model = with_rows(json!([{ "all": true, "attribute": attribute, "value": typed }]));
        let saved: Value = serde_json::from_str(&model.save()).unwrap();
        saved["scenarios"][0]["changes"][0]["value"].clone()
    };
    assert_eq!(one_form("availability", json!(0.94)), json!("94%"));
    assert_eq!(one_form("availability", json!("94.50 %")), json!("94.5%"));
    assert_eq!(one_form("process_time", json!("45s")), json!("00:00:45"));
    assert_eq!(one_form("speed", json!("−10 %")), json!("-10%"), "a minus sign as text has it");
    assert_eq!(one_form("speed", json!("+7.5%")), json!("+7.5%"));
    assert_eq!(one_form("capacity", json!(-1)), json!("unlimited"));
    // The very value the model would hold.
    assert_eq!(values(json!([{ "all": true, "attribute": "availability", "profile": "Jam", "value": "94%" }]), "M1").failures.unwrap()[0].availability, Some(0.94));
}

#[test]
fn whether_it_runs_by_itself_is_saved_only_when_it_isnt_the_default() {
    let off = json!([{ "all": true, "attribute": "breakdowns", "value": "off" }]);
    let saved = |by_itself: bool, rows: &Value| {
        let model = load(&file(json!([{ "name": "S", "runs_by_itself": by_itself, "changes": rows }]), json!([])));
        assert_eq!(run(&model, "S").runs_by_itself, by_itself);
        serde_json::from_str::<Value>(&model.save()).unwrap()["scenarios"][0].get("runs_by_itself").cloned()
    };
    assert_eq!(saved(true, &off), None, "nothing is random, so it does by default");
    assert_eq!(saved(false, &off), Some(json!(false)));
    assert_eq!(saved(false, &json!([])), None);
    assert_eq!(saved(true, &json!([])), Some(json!(true)));
}

#[test]
fn what_is_wrong_with_a_scenario_whatever_the_model_is_a_problem_of_the_file_at_its_place() {
    let row = |row: Value| json!([{ "name": "S", "changes": [row] }]);
    let none = json!([]);
    let cases = [
        (json!([{ "length": "1d" }]), none.clone(), "/scenarios/0/name: a scenario needs a name"),
        (json!([{ "name": "S " }]), none.clone(), "/scenarios/0/name: a name can't start or end with spaces"),
        (json!([{ "name": "S" }, { "name": "S" }]), none.clone(), "/scenarios/1/name: another scenario already has this name"),
        (json!([{ "name": "S", "length": "0" }]), none.clone(), "/scenarios/0/length: a check runs for longer than 0"),
        (json!([{ "name": "S", "observations": 0 }]), none.clone(), "/scenarios/0/observations: a check has from 1 to 10000"),
        (json!([{ "name": "S", "runs": 5 }]), none.clone(), "/scenarios/0/runs: unknown field `runs` in a scenario"),
        (json!([{ "name": "S", "replaces": "T" }]), none.clone(), "/scenarios/0/replaces: unknown field `replaces` in a scenario"),
        (json!({}), none.clone(), "/scenarios: `scenarios` should be a list"),
        (row(json!({ "attribute": "speed", "value": 1 })), none.clone(), "/scenarios/0/changes/0: a row names the objects it changes"),
        (row(json!({ "all": true, "classes": ["Press"], "attribute": "speed", "value": 1 })), none.clone(), "/scenarios/0/changes/0/all: `all` already stands for every object"),
        (row(json!({ "all": true, "value": 1 })), none.clone(), "/scenarios/0/changes/0: `attribute` is missing"),
        (row(json!({ "all": true, "attribute": "speed" })), none.clone(), "/scenarios/0/changes/0: `value` is missing"),
        (row(json!({ "objects": "M1", "attribute": "speed", "value": 1 })), none.clone(), "/scenarios/0/changes/0/objects: `objects` should be a list of names"),
        (row(json!({ "all": true, "attribute": "path", "value": 1 })), none.clone(), "/scenarios/0/changes/0/attribute: a scenario can't change `path`"),
        (row(json!({ "all": true, "attribute": "tool wear", "value": 1 })), none.clone(), "/scenarios/0/changes/0/attribute: a scenario can't change `tool wear`"),
        (row(json!({ "all": true, "attribute": "tool_wear", "value": [1] })), none.clone(), "/scenarios/0/changes/0/value: `tool_wear` can't be [1]: a scenario gives an attribute one value"),
        (row(json!({ "all": true, "attribute": "mu_class", "value": 3 })), none.clone(), "/scenarios/0/changes/0/value: 3 is not a value for `mu_class`: write the name of an MU class"),
        (row(json!({ "all": true, "attribute": "failures", "value": [] })), none.clone(), "/scenarios/0/changes/0/attribute: a scenario changes breakdowns by `breakdowns`"),
        (row(json!({ "all": true, "attribute": "speed", "profile": "Jam", "value": 1 })), none.clone(), "/scenarios/0/changes/0/profile: `profile` names a failure profile"),
        (row(json!({ "all": true, "attribute": "breakdowns", "value": false })), none.clone(), "/scenarios/0/changes/0/value: false is no value for `breakdowns`"),
        (row(json!({ "all": true, "attribute": "availability", "value": "-10%" })), none.clone(), "/scenarios/0/changes/0/value: `availability` takes only a fixed value"),
        (row(json!({ "all": true, "attribute": "availability", "value": "100%" })), none.clone(), "/scenarios/0/changes/0/value: an availability is above 0% and below 100%"),
        (row(json!({ "all": true, "attribute": "availability", "value": "94" })), none.clone(), "/scenarios/0/changes/0/value: \"94\" is not a share"),
        (row(json!({ "all": true, "attribute": "capacity", "value": "+10%" })), none.clone(), "/scenarios/0/changes/0/value: `capacity` takes only a fixed value, a whole number"),
        (row(json!({ "all": true, "attribute": "starting_mus", "value": "unlimited" })), none.clone(), "/scenarios/0/changes/0/value: \"unlimited\" should be a whole number"),
        (row(json!({ "all": true, "attribute": "speed", "value": "10%" })), none.clone(), "/scenarios/0/changes/0/value: \"10%\" needs its sign"),
        (row(json!({ "all": true, "attribute": "process_time", "value": "-100%" })), none.clone(), "/scenarios/0/changes/0/value: a relative value takes away less than 100%"),
        (row(json!({ "all": true, "attribute": "process_time", "value": 45 })), none.clone(), "/scenarios/0/changes/0/value: 45 is not a value for `process_time`"),
        (row(json!({ "all": true, "attribute": "accumulating", "value": "off" })), none.clone(), "/scenarios/0/changes/0/value: \"off\" should be true or false"),
        (none.clone(), json!([{ "id": "e", "text": "Drain.mus_in since start >= 1" }]), "/expectations/0: an expectation names in `scenarios` at least one"),
        (json!([{ "name": "Slow" }]), json!([{ "id": "e", "text": "Drain.mus_in since start >= 1", "scenarios": ["Slowe"] }]), "/expectations/0/scenarios/0: there is no scenario `Slowe`: did you mean `Slow`?"),
        (json!([{ "name": "Slow" }]), json!([{ "id": "e", "text": "Drain.mus_in since start >= 1", "scenarios": ["Slow", "Slow"] }]), "/expectations/0/scenarios/1: it names `Slow` twice"),
        (json!([{ "name": "Slow" }]), json!([{ "id": "e", "text": "Drain.mus_in since start >= 1", "scenarios": ["Slow"], "length": "5d" }]), "/expectations/0/length: a line has no `length` since format version 4"),
    ];
    for (scenarios, expectations, expected) in cases {
        let found = written(&crabsim_model::load(&file(scenarios, expectations).to_string()).expect_err(expected));
        assert!(found.len() == 1 && found[0].starts_with(expected), "{found:#?}\n  expected {expected}");
    }
    let mut staged = file(none.clone(), none);
    staged["stages"] = json!({});
    assert!(written(&crabsim_model::load(&staged.to_string()).unwrap_err())[0].starts_with("/stages: there are no `stages` since format version 4"));
}

#[test]
fn a_file_that_says_it_is_older_has_no_scenarios() {
    let mut version_3 = file(json!([]), json!([{ "id": "e", "text": "Drain.mus_in since start >= 1", "scenarios": ["S"] }]));
    version_3["format_version"] = json!(3);
    let found = written(&crabsim_model::load(&version_3.to_string()).unwrap_err());
    assert!(found.len() == 2 && found[0].starts_with("/scenarios: `scenarios` came with format version 4") && found[1].starts_with("/expectations/0/scenarios: `scenarios` came"), "{found:?}");
}

// ---------- Which objects a row reaches ----------

#[test]
fn a_row_reaches_objects_by_name_and_class_an_instance_named_like_a_class_kept_apart() {
    let changed = |rows: Value| {
        let model = with_rows(rows);
        let run = run(&model, "Test");
        run.changed.iter().map(|row| row.iter().map(|&index| model.instances[index].name.clone()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>()
    };
    let time = |mut row: Value| {
        row["attribute"] = json!("process_time");
        row["value"] = json!("10");
        json!([row])
    };
    assert_eq!(changed(time(json!({ "classes": ["Press"] }))), ["M1 M2"], "derived classes too, and not the Buffer called Press");
    assert_eq!(changed(time(json!({ "classes": ["Station"] }))), ["M1 M2"]);
    assert_eq!(changed(time(json!({ "classes": ["Big press"], "objects": ["M1"] }))), ["M1 M2"]);
    assert_eq!(changed(time(json!({ "classes": ["Press"], "except": { "objects": ["M2"] } }))), ["M1"]);
    assert_eq!(changed(time(json!({ "classes": ["Press"], "except": { "classes": ["Big press"] } }))), ["M1"]);
    assert_eq!(changed(time(json!({ "all": true }))), ["M1 M2"], "every object that has it");
    assert_eq!(changed(json!([{ "objects": ["Press"], "attribute": "capacity", "value": 30 }])), ["Press"]);
    assert_eq!(changed(json!([{ "objects": ["Source"], "attribute": "interval", "value": "+10%" }])), ["Source"]);
    assert_eq!(changed(json!([{ "all": true, "attribute": "breakdowns", "value": "off" }])), ["M1 M2"], "those that had some");
}

#[test]
fn a_row_that_doesnt_fit_the_model_is_a_problem_at_its_place_and_the_model_still_runs() {
    let row = |objects: &str, name: &str, attribute: &str, value: Value| json!([{ objects: [name], "attribute": attribute, "value": value }]);
    let cases = [
        (row("objects", "M3", "speed", json!(1)), "/scenarios/0/changes/0/objects/0: there is no object `M3`"),
        (row("objects", "Conveyor", "speed", json!(1)), "/scenarios/0/changes/0/objects/0: there is no object `Conveyor`: it is a class, which goes into `classes`"),
        (row("classes", "M1", "speed", json!(1)), "/scenarios/0/changes/0/classes/0: there is no class `M1`: it is an object, which goes into `objects`"),
        (row("classes", "Conveyer", "speed", json!(1)), "/scenarios/0/changes/0/classes/0: there is no class `Conveyer`: did you mean `Conveyor`?"),
        (row("classes", "Frame", "speed", json!(1)), "/scenarios/0/changes/0/classes/0: `Frame` is an MU class"),
        (row("classes", "Press", "speed", json!(1)), "/scenarios/0/changes/0/classes/0: `Press` has no `speed`: a Station hasn't one"),
        (row("objects", "M1", "speed", json!(1)), "/scenarios/0/changes/0/objects/0: `M1` has no `speed`: a Station hasn't one"),
        (row("objects", "Belt", "sped", json!(1)), "/scenarios/0/changes/0/attribute: there is no attribute `sped`: did you mean `speed`?"),
        (row("objects", "M1", "tool_ware", json!(1)), "/scenarios/0/changes/0/attribute: there is no attribute `tool_ware`: did you mean `tool_wear`?"),
        (row("objects", "M1", "zzz", json!(1)), "/scenarios/0/changes/0/attribute: there is no attribute `zzz`, and no class declares it in `own_attributes`: a scenario changes breakdowns, "),
        (row("objects", "Source", "mu_class", json!("Fram")), "/scenarios/0/changes/0/value: there is no class `Fram`: did you mean `Frame`?"),
        (row("objects", "Source", "mu_class", json!("Press")), "/scenarios/0/changes/0/value: `Press` is not an MU class"),
        (row("objects", "M1", "mu_class", json!("Frame")), "/scenarios/0/changes/0/objects/0: `M1` has no `mu_class`: a Station hasn't one"),
        (row("classes", "Unplaced", "process_time", json!("9")), "/scenarios/0/changes/0: it reaches no object"),
        (row("classes", "Unplaced", "breakdowns", json!("off")), "/scenarios/0/changes/0: it reaches no object"),
        (row("classes", "Conveyor", "availability", json!("94%")), "/scenarios/0/changes/0: it reaches no object with breakdowns"),
        (row("objects", "Belt", "availability", json!("94%")), "/scenarios/0/changes/0/objects/0: `Belt` has no breakdowns"),
        (json!([{ "all": true, "attribute": "index_time", "value": "9" }]), "/scenarios/0/changes/0: it reaches no object with `index_time`"),
        (json!([{ "all": true, "attribute": "breakdowns", "profile": "Jams", "value": "off" }]), "/scenarios/0/changes/0: it reaches no object with failure profile `Jams`"),
        (json!([{ "all": true, "except": { "objects": ["M9"] }, "attribute": "speed", "value": 1 }]), "/scenarios/0/changes/0/except/objects/0: there is no object `M9`"),
        (
            json!([{ "all": true, "attribute": "breakdowns", "value": "off" }, { "objects": ["M1"], "attribute": "availability", "value": "94%" }]),
            "/scenarios/0/changes/1/objects/0: `M1` has no breakdowns, as an earlier row turned them off",
        ),
    ];
    for (rows, expected) in cases {
        let found = row_problem(rows);
        assert!(found.starts_with(expected), "{found}\n  expected {expected}");
    }
}

#[test]
fn breakdowns_are_off_where_there_are_none_and_in_an_empty_model() {
    let model = with_rows(json!([{ "classes": ["Conveyor"], "attribute": "breakdowns", "value": "off" }, { "objects": ["Drain"], "attribute": "breakdowns", "value": "off" }]));
    assert_eq!(run(&model, "Test").changed, [vec![], vec![]] as [Vec<usize>; 2]);
    let empty = Model { scenarios: Scenario::starting(), ..Model::default() };
    assert!(empty.check().is_empty() && empty.scenario_problems().is_empty() && empty.warnings().is_empty());
    let text = empty.save();
    assert_eq!(load(&serde_json::from_str(&text).unwrap()), empty);
}

// ---------- The scenario's model ----------

#[test]
fn a_class_reaches_objects_with_their_own_value_and_the_model_stays_as_it_is() {
    let model = with_rows(json!([{ "classes": ["Press"], "attribute": "process_time", "value": "-10%" }, { "classes": ["Conveyor"], "attribute": "speed", "value": "-10%" }]));
    let before = model.clone();
    let slower = run(&model, "Test").model;
    assert_eq!(model, before);
    assert_eq!(resolved(&slower, "M1").process_time, Some(secs(36)), "its class's 40 s");
    let own = resolved(&slower, "M2");
    assert_eq!(own.process_time, Some(secs(45)), "its own 50 s");
    assert_eq!(own.process_time_rules.unwrap(), ["when class = Frame then 27s", "when class = MU then default"], "every line's time too");
    assert_eq!(resolved(&slower, "Belt").speed, Some(0.8 * 90.0 / 100.0));
    // A fixed time is every MU's.
    let fixed = values(json!([{ "classes": ["Press"], "attribute": "process_time", "value": "10" }]), "M2");
    assert_eq!((fixed.process_time, fixed.process_time_rules), (Some(secs(10)), None));
    // Its lines and scenarios are where they were, and it saves as a file.
    assert_eq!(slower.scenarios, model.scenarios);
    assert_eq!(crabsim_model::load(&slower.save()).unwrap(), slower);
}

#[test]
fn rows_apply_in_order_each_to_what_those_before_left() {
    let time = |rows: Value| values(rows, "M1").process_time.unwrap();
    let press = |value: &str| json!({ "classes": ["Press"], "attribute": "process_time", "value": value });
    let m1 = |value: &str| json!({ "objects": ["M1"], "attribute": "process_time", "value": value });
    assert_eq!(time(json!([press("30"), m1("20")])), secs(20), "the lower one holds");
    assert_eq!(time(json!([m1("20"), press("30")])), secs(30));
    assert_eq!(time(json!([press("+10%"), m1("-50%")])), secs(22), "40 s, 44 s, 22 s");
    assert_eq!(time(json!([m1("20"), press("+10%")])), secs(22));
}

#[test]
fn every_kind_of_value_is_set() {
    let set = |instance: &str, attribute: &str, value: Value| values(json!([{ "objects": [instance], "attribute": attribute, "value": value }]), instance);
    assert_eq!(set("Source", "interval", json!("-50%")).interval, Some(secs(30)));
    assert_eq!(set("Source", "limit", json!(12)).limit, Some(12));
    assert_eq!(set("M1", "load_time", json!("5s")).load_time, Some(secs(5)));
    assert_eq!(set("M1", "unload_time", json!("5s")).unload_time, Some(secs(5)));
    assert_eq!(set("M1", "capacity", json!(2)).capacity, Some(Capacity::Limited(2)));
    assert_eq!(set("Press", "capacity", json!("unlimited")).capacity, Some(Capacity::Unlimited));
    assert_eq!(set("Press", "dwelling_time", json!("1:00")).dwelling_time, Some(secs(60)));
    assert_eq!(set("Press", "starting_mus", json!(0)).starting_mus, Some(0));
    assert_eq!(set("Press", "stop_freezes_dwelling", json!(true)).stop_freezes_dwelling, Some(true));
    assert_eq!(set("Belt", "gap", json!(0.3)).gap, Some(0.3));
    assert_eq!(set("Belt", "speed", json!(1.5)).speed, Some(1.5));
    assert_eq!(set("Belt", "accumulating", json!(false)).accumulating, Some(false));
    // And those of the object types the line hasn't.
    let others: Value = json!({
        "format_version": 4,
        "instances": [{ "name": "In", "class": "Source", "attributes": { "interval": "60" } }, { "name": "T", "class": "IndexingTable" }, { "name": "X", "class": "CrossConveyor" }, { "name": "Out", "class": "Drain" }],
        "connections": [
            { "from": "In", "to": "T", "exit": 1, "entrance": 1 },
            { "from": "T", "to": "X", "exit": 1, "entrance": 1, "to_side": "left" },
            { "from": "X", "to": "Out", "exit": 1, "entrance": 1, "from_side": "right" }
        ],
        "scenarios": [{ "name": "Test", "changes": [
            { "all": true, "attribute": "index_time", "value": "+50%" },
            { "all": true, "attribute": "switch_time", "value": "+50%" },
            { "all": true, "attribute": "turn_time", "value": "+50%" },
            { "all": true, "attribute": "release_time", "value": "4" }
        ] }]
    });
    let model = run(&load(&others), "Test").model;
    assert_eq!(resolved(&model, "T").index_time, Some(secs(3)));
    let cross = resolved(&model, "X");
    assert_eq!((cross.switch_time, cross.turn_time, cross.release_time), (Some(secs(3)), Some(secs(3)), Some(secs(4))));
}

#[test]
fn breakdowns_change_for_every_profile_or_one_and_those_left_keep_their_random_numbers() {
    let profiles = |rows: Value| values(rows, "M1").failures.unwrap();
    let all = |attribute: &str, value: &str| json!({ "all": true, "attribute": attribute, "value": value });
    let jam = |attribute: &str, value: &str| json!({ "all": true, "attribute": attribute, "profile": "Jam", "value": value });
    assert!(profiles(json!([all("breakdowns", "off")])).is_empty());
    let tool = json!([{ "all": true, "attribute": "breakdowns", "profile": "Tool", "value": "off" }]);
    let left = profiles(tool);
    assert_eq!((left.len(), left[0].name.as_str(), left[0].stream), (1, "Jam", Some(0)), "its place's stream, kept whatever its place");

    // A time between failures given whole keeps its shape, at the mean the availability needs:
    // 20 minutes of repair in 10% of the time.
    let both = profiles(json!([all("availability", "90%")]));
    assert_eq!((both[0].availability, both[0].time_between_failures.clone()), (Some(0.9), None));
    let normal = |mean: u64, std: u64| Some(TimeBetweenFailures::Given(TimeDistribution::Normal { mean: secs(mean * 60), std: secs(std) }));
    assert_eq!(both[1].time_between_failures, normal(180, 1350));
    assert!((both[1].availability_share() - 0.9).abs() < 1e-9);

    // A repair time keeps its shape too, and an availability a row before gave.
    let longer = profiles(json!([jam("repair_time", "+50%")]));
    assert_eq!(longer[0].repair_time, TimeDistribution::Erlang { mean: secs(900), k: 2 });
    assert_eq!(longer[1].repair_time, TimeDistribution::Constant(secs(1200)));
    assert_eq!(profiles(json!([jam("repair_time", "5min")]))[0].repair_time, TimeDistribution::Erlang { mean: secs(300), k: 2 });
    for rows in [json!([all("availability", "90%"), all("repair_time", "40min")]), json!([all("repair_time", "40min"), all("availability", "90%")])] {
        let both = profiles(rows);
        assert_eq!(both[1].time_between_failures, normal(360, 2700));
        assert!(both.iter().all(|profile| (profile.availability_share() - 0.9).abs() < 1e-9));
    }
}

#[test]
fn a_row_that_makes_the_model_invalid_is_a_problem_at_that_row() {
    let capacity = |capacity: u64| json!({ "classes": ["Buffer"], "attribute": "capacity", "value": capacity });
    let starting = |count: u64| json!({ "classes": ["Buffer"], "attribute": "starting_mus", "value": count });
    let speed = json!({ "all": true, "attribute": "speed", "value": 1 });
    assert_eq!(row_problem(json!([speed, capacity(3), speed])), "/scenarios/0/changes/1: the model can't run with this value at `Press`: it starts with 5 MUs but holds only 3");
    // What a later row puts right is no problem.
    assert!(with_rows(json!([capacity(3), starting(2)])).scenario_problems().is_empty());
    assert!(row_problem(json!([capacity(3), starting(2), starting(9)])).starts_with("/scenarios/0/changes/2: "));
    // Nor one that isn't of an object: a Source without an interval whose MUs take no time.
    let found = row_problem(json!([{ "classes": ["Conveyor"], "attribute": "speed", "value": 0 }]));
    assert!(found.starts_with("/scenarios/0/changes/0: the model can't run with this value at `Belt`: a speed must be above 0"), "{found}");
    // So close to never failing that the engine can't tell.
    let found = row_problem(json!([{ "all": true, "attribute": "availability", "profile": "Jam", "value": "99.999999%" }]));
    assert!(found.contains("an availability must be above 0% and below 100%"), "{found}");
    // Several at once are one problem.
    let found = row_problem(json!([{ "classes": ["Press"], "attribute": "capacity", "value": 0 }]));
    assert!(found.ends_with(", and 1 more like it"), "{found}");
}

#[test]
fn a_needed_line_is_sized_by_the_class_with_the_scenarios_time() {
    // 40 s at 90 an hour is one Station's work; at double the time it takes two.
    let row = |row: Value| {
        let mut row = row;
        row["attribute"] = json!("process_time");
        row["value"] = json!("+100%");
        json!([{ "name": "Slow", "changes": [row] }])
    };
    let needed = |rows: Value| {
        let line = json!([{ "id": "enough", "text": "Press.count = needed for 90/h", "scenarios": ["Slow"] }]);
        let model = run(&load(&file(rows, line)), "Slow").model;
        model.bound_expectations()[0].needed.clone().unwrap().unwrap().needed
    };
    assert_eq!(needed(json!([{ "name": "Slow" }])), 1);
    assert_eq!(needed(row(json!({ "classes": ["Press"] }))), 2);
    assert_eq!(needed(row(json!({ "all": true }))), 2);
    // Part of the class's Stations leave the class's time as it is.
    assert_eq!(needed(row(json!({ "classes": ["Press"], "except": { "objects": ["M2"] } }))), 1);
}

#[test]
fn a_line_that_no_longer_fits_makes_only_the_scenarios_it_counts_in_invalid() {
    // Two classes of MUs take 40 s each, one by its work plan, whose time stays.
    let needed = |scenario: &str| {
        let mut file = file(
            json!([{ "name": "Slower", "changes": [{ "classes": ["Press"], "attribute": "process_time", "value": "+10%" }] }, { "name": "As it is" }]),
            json!([{ "id": "enough", "text": "Press.count = needed for 60/h", "scenarios": [scenario] }]),
        );
        file["classes"][3]["attributes"] = json!({ "work_plan": [{ "at": "M1", "process_time": "40" }] });
        file["instances"].as_array_mut().unwrap().push(json!({ "name": "Other", "class": "Source", "attributes": { "interval": "60" } }));
        file["connections"].as_array_mut().unwrap().push(json!({ "from": "Other", "to": "M1", "exit": 1, "entrance": 2 }));
        load(&file)
    };
    assert_eq!(needed("As it is").scenario_problems(), []);
    let found = written(&needed("Slower").scenario_problems());
    assert!(found.len() == 1 && found[0].starts_with("/scenarios/0/changes/0: the model can't run with this value at `enough`: "), "{found:?}");
}

#[test]
fn settings_have_their_defaults_by_whether_anything_is_random() {
    let model = load(&file(json!([{ "name": "Off", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] }, { "name": "On" }, { "name": "Own", "length": "8h", "warm_up": "1h", "observations": 3 }]), json!([])));
    let of = |name: &str| {
        let run = run(&model, name);
        (run.settings.length, run.settings.warm_up, run.settings.observations, run.random, run.runs_by_itself)
    };
    assert_eq!(of("Off"), (secs(86_400), SimTime::ZERO, 1, false, true));
    assert_eq!(of("On"), (secs(86_400), SimTime::ZERO, 10, true, false));
    assert_eq!(of("Own"), (secs(8 * 3600), secs(3600), 3, true, false));
    assert!(model.in_scenario("Another").is_none());
}

#[test]
fn without_breakdowns_a_run_is_the_deterministic_run_seed_for_seed() {
    let demo = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../models/demo.json")).unwrap();
    let after = crabsim_model::load(&demo).unwrap();
    let state = |mut run: crabsim::SimulationRun| {
        run.init().unwrap();
        run.advance_to(secs(4 * 86_400)).unwrap();
        format!("{:?}", run.state())
    };
    for seed in [1, 7] {
        assert_eq!(state(run(&after, WITHOUT_BREAKDOWNS).model.to_description().build(seed)), state(after.to_description().build_deterministic(seed)));
        assert_eq!(state(run(&after, WITH_BREAKDOWNS).model.to_description().build(seed)), state(after.to_description().build(seed)));
    }
}

// ---------- Bounds and warnings ----------

fn warnings(model: &Model) -> Vec<String> {
    // Not those about the model as it is, such as conveyors' ends.
    written(&model.warnings()).into_iter().filter(|warning| ["/scenarios", "/expectations", "/requests"].iter().any(|at| warning.starts_with(at))).collect()
}

#[test]
fn a_line_is_bounded_in_each_scenario_it_counts_in_on_that_scenarios_model() {
    let off = json!([{ "all": true, "attribute": "breakdowns", "value": "off" }]);
    let model = load(&file(
        json!([{ "name": "Off", "changes": off }, { "name": "On" }, { "name": "Fast", "length": "10d", "changes": [{ "objects": ["Source"], "attribute": "interval", "value": "-50%" }] }]),
        json!([
            { "id": "fails", "text": "M1.failures since start >= 1", "scenarios": ["Off", "On"] },
            { "id": "rate", "text": "Source.mus_out since start >= 2000", "scenarios": ["On", "Fast"] },
            { "id": "at-most", "text": "M1.working_share since start <= 50%", "scenarios": ["On"] },
            { "id": "at-least", "text": "M1.working_share since start >= 60%", "scenarios": ["Fast"] }
        ]),
    ));
    assert_eq!(
        warnings(&model),
        [
            "/expectations/0/text: in \"Off\", it can't be met: M1 never fails there, its breakdowns being off",
            "/expectations/1/text: in \"On\", it can't be met: at most 1441 MUs can leave Source in the 1d measured, as Source (an MU every 1min) lets no more through"
        ],
        "each in the scenario it holds in, and the last two never meet in one"
    );
    assert_eq!(model.scenario_bounds("Off").len(), 1);
    assert!(model.scenario_bounds("Fast").is_empty());
    // In one scenario they contradict each other.
    let mut together = model.clone();
    together.expectations[2].scenarios.push("Fast".into());
    assert!(warnings(&together).iter().any(|warning| warning.starts_with("/expectations/3/text: in \"Fast\", it contradicts at-most")));
}

#[test]
fn what_is_probably_a_mistake_in_a_scenario_is_a_warning() {
    let mut planned = file(
        json!([{ "name": "Off", "observations": 5, "changes": [
            { "all": true, "attribute": "breakdowns", "value": "off" },
            { "classes": ["Press"], "except": { "objects": ["Belt"], "classes": ["Unplaced", "Big press"] }, "attribute": "process_time", "value": "-10%" }
        ] }, { "name": "On" }]),
        json!([
            { "id": "exact", "text": "Drain.throughput_per_hour since start = 48/h", "scenarios": ["On"] },
            { "id": "exact-off", "text": "Drain.throughput_per_hour since start = 48/h", "scenarios": ["Off"] },
            { "id": "measured", "text": "Drain.throughput_per_hour since start = 48/h ± 3%", "scenarios": ["On"] },
            { "id": "target", "text": "Drain.throughput_per_hour since start >= 48/h", "scenarios": ["On"] }
        ]),
    );
    planned["classes"][3]["attributes"] = json!({ "work_plan": [{ "at": "M1", "process_time": "35" }] });
    let found = warnings(&load(&planned));
    let expected = [
        "/scenarios/0/observations: nothing is random in this scenario, so its 5 runs are all the same: 1 is enough",
        "/scenarios/0/changes/1/except/objects/0: the row doesn't reach `Belt` anyway",
        "/scenarios/0/changes/1/except/classes/0: the row doesn't reach `Unplaced` anyway",
        "/scenarios/0/changes/1: the work plan of `Frame` gives `M1` a process time of its own",
        "/expectations/0/text: it counts in a scenario with breakdowns, where `=` without a tolerance",
        "/expectations/2: a reference figure says where it came from",
    ];
    assert_eq!(found.len(), expected.len(), "{found:#?}");
    for (found, expected) in found.iter().zip(expected) {
        assert!(found.starts_with(expected), "{found}\n  expected {expected}");
    }
}

// ---------- Changing scenarios, and requests ----------

fn agreed() -> Model {
    load(&file(
        json!([{ "name": "A" }, { "name": "B" }, { "name": "C" }]),
        json!([
            { "id": "one", "text": "Drain.mus_in since start >= 1", "scenarios": ["A"] },
            { "id": "two", "text": "Drain.mus_in since start >= 2", "scenarios": ["A", "B"] }
        ]),
    ))
}

fn scenarios_of(model: &Model) -> Vec<String> {
    model.expectations.iter().map(|line| format!("{} {}", line.id, line.scenarios.join(" "))).collect()
}

/// `model` with a waiting request `r1` holding these scenarios and drafts, read from a file.
fn with_request(model: &Model, scenarios: Value, drafts: Value) -> Model {
    let mut file: Value = serde_json::from_str(&model.save()).unwrap();
    let mut request = json!({ "id": "r1", "reason": "to try", "scenarios": scenarios });
    if drafts.as_array().is_some_and(|drafts| !drafts.is_empty()) {
        request["drafts"] = drafts;
    }
    file["requests"] = json!([request]);
    load(&file)
}

#[test]
fn a_scenario_is_renamed_with_what_names_it_and_removed_unless_a_line_counts_in_it_alone() {
    let mut model = with_request(&agreed(), json!([{ "name": "A", "length": "2d 00:00:00", "replaces": "A" }]), json!([{ "id": "three", "text": "Drain.mus_in since start >= 3", "scenarios": ["B", "A"] }]));
    model.rename_scenario("A", "Alpha").unwrap();
    assert_eq!(scenarios_of(&model), ["one Alpha", "two Alpha B"]);
    let request = &model.requests[0];
    assert_eq!(request.lines().next().unwrap().scenarios, ["B", "Alpha"]);
    assert_eq!((request.scenarios[0].replaces.as_deref(), request.scenarios[0].scenario.as_ref().unwrap().name.as_str()), (Some("Alpha"), "Alpha"));
    assert!(model.rename_scenario("Alpha", "B").unwrap_err().contains("already called `B`"));
    assert!(model.rename_scenario("A", "D").unwrap_err().contains("there is no scenario `A`"));

    assert_eq!(model.remove_scenario("Alpha").unwrap_err(), "`one` counts in `Alpha` alone: remove it first, or have it count in another scenario");
    model.remove_scenario("B").unwrap();
    assert_eq!(scenarios_of(&model), ["one Alpha", "two Alpha"]);
    assert_eq!(model.requests[0].lines().next().unwrap().scenarios, ["Alpha"]);
    assert!(model.check().is_empty());
}

#[test]
fn renaming_in_a_file_carries_into_scenarios_as_renaming_in_a_model_does() {
    let text = load(&everything()).save();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    let mut model = load(&file);
    rename_in_file(&mut file, Renamed::Class, "Press", "Welding/Press");
    model.rename_class("Press", "Welding/Press");
    assert_eq!(fixed_form(file.clone()), model.save());
    assert_eq!(file["scenarios"][1]["changes"][0]["classes"], json!(["Welding/Press"]));
    rename_in_file(&mut file, Renamed::Scenario, "A bad month", "October");
    model.rename_scenario("A bad month", "October").unwrap();
    assert_eq!(fixed_form(file.clone()), model.save());
    rename_in_file(&mut file, Renamed::Instance, "M1", "First");
    rename_in_file(&mut file, Renamed::Instance, "Source", "Orders");
    let rows = |at: &str| file.pointer(at).unwrap().clone();
    assert_eq!(rows("/scenarios/1/changes/0/except"), json!({ "objects": ["First"], "classes": ["Unplaced"] }));
    assert_eq!(rows("/scenarios/1/changes/1/objects"), json!(["First", "M2"]));
    assert_eq!(rows("/requests/1/scenarios/0/changes/0/objects"), json!(["Orders"]));
    assert!(load(&file).scenario_problems().is_empty());
}

#[test]
fn accepting_a_request_applies_its_scenarios_and_then_its_lines() {
    let mut model = with_request(
        &agreed(),
        json!([{ "name": "Alpha", "observations": 30, "replaces": "A" }, { "removes": "B" }, { "name": "D" }]),
        json!([{ "id": "three", "text": "Drain.mus_in since start >= 3", "scenarios": ["D", "Alpha"] }]),
    );
    assert_eq!(model.scenarios.len(), 3, "nothing applies while it waits");
    assert_eq!(model.lines_in("A"), [0, 1]);
    model.answer("r1", Answer::Accept, None, "t").unwrap();
    assert_eq!(model.scenarios.iter().map(|scenario| (scenario.name.as_str(), scenario.run.observations)).collect::<Vec<_>>(), [("Alpha", Some(30)), ("C", None), ("D", None)]);
    assert_eq!(scenarios_of(&model), ["one Alpha", "two Alpha", "three D Alpha"]);
    assert_eq!(model.requests[0].scenarios.len(), 3, "kept as the record");
    assert!(model.check().is_empty());
    assert_eq!(load(&serde_json::from_str(&model.save()).unwrap()), model);
}

#[test]
fn a_request_whose_scenarios_dont_fit_any_more_waits_with_a_warning_and_cant_be_accepted() {
    let line = |scenario: &str| json!([{ "id": "three", "text": "Drain.mus_in since start >= 3", "scenarios": [scenario] }]);
    let none = json!([]);
    let cases = [
        (json!([{ "name": "E", "replaces": "Gone" }]), none.clone(), "/requests/0/scenarios/0/replaces: there is no scenario `Gone`"),
        (json!([{ "removes": "Gone" }]), none.clone(), "/requests/0/scenarios/0/removes: there is no scenario `Gone`"),
        (json!([{ "name": "A" }]), none.clone(), "/requests/0/scenarios/0/name: there is already a scenario `A`: to change it, name it in `replaces`"),
        (json!([{ "removes": "A" }]), none.clone(), "/requests/0/scenarios/0/removes: `one` counts in `A` alone"),
        (json!([{ "removes": "C" }]), line("C"), "/requests/0/drafts/0/scenarios/0: this request removes the scenario `C`"),
        (json!([{ "name": "D" }]), line("Gone"), "/requests/0/drafts/0/scenarios/0: there is no scenario `Gone`"),
    ];
    for (scenarios, drafts, expected) in cases {
        let mut model = with_request(&agreed(), scenarios, drafts);
        let found = warnings(&model);
        assert!(found.len() == 1 && found[0].starts_with(expected), "{found:#?}\n  expected {expected}");
        let before = model.clone();
        let refused = model.answer("r1", Answer::Accept, None, "t").unwrap_err();
        assert!(refused.contains(expected.split_once(": ").unwrap().1), "{refused}");
        assert_eq!(model, before);
        model.answer("r1", Answer::Decline, Some("no"), "t").unwrap();
    }
    // Taking out the line that counts in it alone lets it go.
    let mut model = with_request(&agreed(), json!([{ "removes": "A" }]), json!([{ "removes": "one" }]));
    model.answer("r1", Answer::Accept, None, "t").unwrap();
    assert_eq!(scenarios_of(&model), ["two B"]);
}

#[test]
fn a_requests_own_scenarios_are_checked_as_the_models_are() {
    let mut file: Value = serde_json::from_str(&agreed().save()).unwrap();
    file["requests"] = json!([{ "id": "r1", "reason": "to try", "scenarios": [{ "name": "D", "changes": [{ "objects": ["M9"], "attribute": "process_time", "value": "9" }] }] }]);
    let found = written(&load(&file).scenario_problems());
    assert!(found[0].starts_with("/requests/0/scenarios/0/changes/0/objects/0: there is no object `M9`"), "{found:?}");
    file["requests"][0]["scenarios"] = json!([{ "name": "D", "length": "0" }, { "name": "D" }, { "removes": "A", "name": "A" }, { "removes": "A" }]);
    let found = written(&crabsim_model::load(&file.to_string()).unwrap_err());
    let expected = ["/requests/0/scenarios/0/length: ", "/requests/0/scenarios/1/name: this request already proposes", "/requests/0/scenarios/2: a request that removes", "/requests/0/scenarios/3/removes: this request already"];
    assert_eq!(found.len(), 4, "{found:#?}");
    for (found, expected) in found.iter().zip(expected) {
        assert!(found.starts_with(expected), "{found}\n  expected {expected}");
    }
}

// ---------- Converting stages ----------

/// The line above as a file of version 3 with these lines, requests and stages.
fn version_3(expectations: Value, requests: Value, stages: Value) -> Value {
    let mut file = file(json!([]), expectations);
    file.as_object_mut().unwrap().remove("scenarios");
    file["format_version"] = json!(3);
    file["requests"] = requests;
    file["stages"] = stages;
    file
}

fn line(id: &str, settings: Value) -> Value {
    let mut line = json!({ "id": id, "text": "Drain.mus_in since start >= 1" });
    line.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    line
}

fn conditions(model: &Model) -> Vec<(&str, Option<SimTime>, Option<SimTime>, Option<u32>)> {
    model.scenarios.iter().map(|scenario| (scenario.name.as_str(), scenario.run.length, scenario.run.warm_up, scenario.run.observations)).collect()
}

const DAY: u64 = 86_400;

/// What a draft left to its stage goes with the stages: the record stays as it was written.
#[test]
fn an_answered_draft_that_relied_on_its_stage_stays_as_written() {
    let accepted = json!([{ "id": "r1", "words": "x", "state": "accepted", "drafts": [line("a", json!({})), line("b", json!({ "stage": "validation" }))] }]);
    let model = load(&version_3(json!([line("a", json!({}))]), accepted.clone(), json!({ "verification": { "length": "2d" } })));
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["requests"], accepted);
    assert_eq!(load(&saved), model);
}

/// Only the missing version is told, not every line written before scenarios.
#[test]
fn an_older_file_without_its_version_has_that_one_problem() {
    let mut file = version_3(json!([line("a", json!({})), line("b", json!({ "stage": "validation" }))]), json!([]), json!({}));
    file.as_object_mut().unwrap().remove("format_version");
    let problems = written(&crabsim_model::load(&file.to_string()).unwrap_err());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`format_version` is missing"));
}

#[test]
fn a_model_with_no_lines_gets_the_two_scenarios_with_its_stages_settings() {
    let model = load(&version_3(json!([]), json!([]), json!({})));
    assert_eq!(model.scenarios, Scenario::starting());
    let model = load(&version_3(json!([]), json!([]), json!({ "validation": { "length": "30d", "observations": 20 } })));
    assert_eq!(conditions(&model), [(WITHOUT_BREAKDOWNS, None, None, None), (WITH_BREAKDOWNS, Some(secs(30 * DAY)), None, Some(20))]);
}

/// The lines and settings of the owner's three trial models with expectations (2026-12-02 to
/// 2026-12-07), whose lines all fell into two groups.
#[test]
fn the_trials_lines_count_in_the_scenario_with_the_settings_they_were_checked_with() {
    let validation = |length: &str, warm_up: &str, runs: u32| json!({ "stage": "validation", "length": length, "warm_up": warm_up, "observations": runs });
    let settings = |length: u64, warm_up: u64, observations: u32| Settings { length: secs(length * 3600), warm_up: secs(warm_up * 3600), observations };
    let trials = [
        (json!({ "length": "10:00:00", "warm_up": "02:00:00" }), validation("5d 00:00:00", "08:00:00", 34), [settings(10, 2, 1), settings(120, 8, 34)]),
        (json!({ "length": "20:00:00", "warm_up": "06:00:00" }), validation("1d 16:00:00", "08:00:00", 10), [settings(20, 6, 1), settings(40, 8, 10)]),
        (json!({ "length": "1d 00:00:00", "warm_up": "04:00:00" }), validation("20d 00:00:00", "1d 00:00:00", 20), [settings(24, 4, 1), settings(480, 24, 20)]),
    ];
    for (verify, validate, expected) in trials {
        let lines = json!([line("pitch", verify.clone()), line("net-output", validate.clone()), line("availability", validate.clone())]);
        let file = version_3(lines, json!([{ "id": "r1", "words": "ship", "state": "accepted", "drafts": [line("old", validate)] }]), json!({}));
        let after = load(&file);
        assert_eq!(scenarios_of(&after), ["pitch Without breakdowns", "net-output With breakdowns", "availability With breakdowns"]);
        assert_eq!(after.scenarios.len(), 2);
        assert_eq!([WITHOUT_BREAKDOWNS, WITH_BREAKDOWNS].map(|name| run(&after, name).settings), expected);
        assert!(after.expectations.iter().all(|line| line.in_stage.is_none()));
        let saved = after.save();
        // The answered request's drafts are its record, as written, and stay so in the file.
        let drafts = |file: &Value| file["requests"][0]["drafts"].clone();
        assert_eq!(drafts(&serde_json::from_str(&saved).unwrap()), drafts(&file));
        assert!(saved.contains("\"format_version\": 5") && !saved.contains("\"stages\""));
        assert_eq!(crabsim_model::load(&saved).unwrap(), after);
    }
}

#[test]
fn further_settings_of_a_stage_become_scenarios_named_by_what_differs_waiting_drafts_included() {
    let validation = |settings: Value| {
        let mut settings = settings;
        settings["stage"] = json!("validation");
        settings
    };
    let file = version_3(
        json!([
            line("v", json!({})),
            line("a", validation(json!({}))),
            line("b", validation(json!({ "length": "5d" }))),
            line("c", validation(json!({ "length": "5d", "observations": 20 }))),
            line("d", validation(json!({ "warm_up": "90min" }))),
            line("e", validation(json!({ "length": "2d" })))
        ]),
        json!([
            { "id": "r1", "words": "x", "drafts": [line("f", validation(json!({ "observations": 1, "warm_up": "0" }))), { "removes": "a" }] },
            { "id": "r2", "words": "x", "state": "declined", "drafts": [line("g", validation(json!({ "length": "7d" })))] }
        ]),
        json!({ "validation": { "length": "2d", "warm_up": "8h" } }),
    );
    let model = load(&file);
    assert_eq!(
        conditions(&model),
        [
            (WITHOUT_BREAKDOWNS, Some(secs(DAY)), None, None),
            (WITH_BREAKDOWNS, Some(secs(2 * DAY)), Some(secs(8 * 3600)), None),
            ("With breakdowns, 5 days", Some(secs(5 * DAY)), Some(secs(8 * 3600)), None),
            ("With breakdowns, 5 days, 20 runs", Some(secs(5 * DAY)), Some(secs(8 * 3600)), Some(20)),
            ("With breakdowns, 90 minutes warm-up", Some(secs(2 * DAY)), Some(secs(5400)), None),
            ("With breakdowns, no warm-up, 1 run", Some(secs(2 * DAY)), None, Some(1)),
        ]
    );
    assert_eq!(model.expectations[5].scenarios, [WITH_BREAKDOWNS], "its settings are those of the first");
    assert_eq!(model.requests[0].lines().next().unwrap().scenarios, ["With breakdowns, no warm-up, 1 run"]);
    let declined = model.requests[1].lines().next().unwrap();
    assert_eq!((model.requests[1].state, declined.scenarios.len(), declined.in_stage), (RequestState::Declined, 0, Some(InStage { validation: true, run: RunSettings { length: Some(secs(7 * DAY)), ..RunSettings::default() } })));
    assert_eq!(crabsim_model::load(&model.save()).unwrap(), model);
}

#[test]
fn the_number_of_runs_stays_where_nothing_breaks_down() {
    let runs = |validation: Value, code: bool| {
        let mut settings = validation;
        settings["stage"] = json!("validation");
        let mut file = version_3(json!([line("a", settings)]), json!([]), json!({}));
        file["classes"][0]["attributes"] = json!({});
        if code {
            file["instances"][1]["attributes"] = json!({ "on_entry": { "code": { "function": "routing.watch" } } });
        }
        load(&file).scenarios[1].run.observations
    };
    assert_eq!(runs(json!({}), false), None, "ten would all be the same as one");
    assert_eq!(runs(json!({}), true), Some(10), "code may draw random numbers");
    assert_eq!(runs(json!({ "observations": 10 }), false), Some(10), "as it was agreed");
}

#[test]
fn an_older_files_problems_are_where_the_file_has_them() {
    let mut file = version_3(json!([line("a", json!({ "length": "0" }))]), json!([]), json!({}));
    assert_eq!(written(&crabsim_model::load(&file.to_string()).unwrap_err()), ["/expectations/0/length: a check runs for longer than 0"]);
    // Version 2 is read through version 3.
    file["format_version"] = json!(2);
    file["expectations"] = json!([line("a", json!({ "state": "accepted" })), line("b", json!({ "stage": "validation", "length": "3d" }))]);
    let model = load(&file);
    assert_eq!(scenarios_of(&model), ["a Without breakdowns"]);
    assert_eq!(model.requests[0].lines().next().unwrap().scenarios, [WITH_BREAKDOWNS]);
    assert_eq!(model.scenarios[1].run.length, Some(secs(3 * DAY)));
}

/// The owner's trial models themselves, by their folder in `CRABSIM_TRIALS`: converted, each line
/// in a scenario with its settings, and running as before.
#[test]
#[ignore = "reads the trials' folder named by CRABSIM_TRIALS"]
fn the_trial_models_convert() {
    let trials = std::env::var("CRABSIM_TRIALS").expect("CRABSIM_TRIALS names the trials' folder");
    let mut read = 0;
    for trial in std::fs::read_dir(trials).unwrap() {
        let Ok(models) = std::fs::read_dir(trial.unwrap().path().join("models")) else { continue };
        for path in models.map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|extension| extension == "json")) {
            let text = std::fs::read_to_string(&path).unwrap();
            let after = crabsim_model::load(&text).unwrap();
            assert!(after.scenario_problems().is_empty());
            assert_eq!(crabsim_model::load(&after.save()).unwrap(), after);
            println!("{}: {:?}\n  {:?}\n  {:#?}", path.display(), conditions(&after), scenarios_of(&after), warnings(&after));
            read += 1;
        }
    }
    assert!(read >= 3);
}

#[test]
fn a_detour_names_an_object_or_a_class_and_is_renamed_with_either() {
    let detour = |to: &str| json!([{ "classes": ["Press"], "attribute": "detour", "value": to }]);
    assert_eq!(values(detour("Belt"), "M2").detour.as_deref(), Some("Belt"));
    assert_eq!(values(detour("Conveyor"), "M1").detour.as_deref(), Some("Conveyor"));
    assert_eq!(row_problem(detour("Bel")), "/scenarios/0/changes/0/value: nothing is called `Bel` (did you mean `Belt`?): a destination is an instance or a class");
    assert_eq!(row_problem(detour("Frame")), "/scenarios/0/changes/0/value: `Frame` is an MU class, not a place: a destination is an instance, or a class of Sources, Stations, Buffers, Drains or Conveyors");

    let mut renamed = file(json!([{ "name": "Test", "changes": detour("Big press") }]), json!([]));
    assert!(rename_in_file(&mut renamed, Renamed::Class, "Big press", "Giant").is_empty());
    assert_eq!(renamed["scenarios"][0]["changes"][0]["value"], "Giant");
    let mut model = with_rows(detour("Big press"));
    model.rename_class("Big press", "Giant");
    assert_eq!(model.scenarios[0].changes[0].value, crabsim_model::NewValue::Object("Giant".into()));
    // `Press` is a class and a Buffer, and a detour to it goes to the Buffer.
    let mut both = file(json!([{ "name": "Test", "changes": detour("Press") }]), json!([]));
    let mut model = load(&both);
    model.rename_class("Press", "Puncher");
    assert!(rename_in_file(&mut both, Renamed::Class, "Press", "Puncher").is_empty());
    assert_eq!((&both["scenarios"][0]["changes"][0]["value"], &both["scenarios"][0]["changes"][0]["classes"]), (&json!("Press"), &json!(["Puncher"])));
    assert_eq!((model.scenarios[0].changes[0].value.text().as_str(), model.scenarios[0].changes[0].classes[0].as_str()), ("Press", "Puncher"));
}

#[test]
fn a_scenario_names_attributes_as_the_schema_and_a_class_do() {
    // What a class of objects can't declare, a row can't name as the user's own.
    let validator = jsonschema::validator_for(&schema()).unwrap();
    let names = crabsim_model::Attribute::ALL.into_iter().map(crabsim_model::Attribute::name).chain(["load", "class", "step", "state", "mus", "blocked", "holding", "working_share", "availability", "repair_time", "breakdowns", "failures", "mu_attributes", "weight", "Weight_2", "2nd", "a b", ""]);
    for name in names {
        let row = with_a_row(name);
        let read = Changeable::named(name);
        assert_eq!(read.is_ok(), validator.is_valid(&row), "{name}");
        let mut declared = file(json!([]), json!([]));
        declared["classes"][4]["attributes"] = json!({ "own_attributes": { name: { "type": "Float" } } });
        assert_eq!(matches!(read, Ok(Changeable::Own(_))), crabsim_model::load(&declared.to_string()).is_ok(), "{name}");
    }
}

fn with_a_row(attribute: &str) -> Value {
    file(json!([{ "name": "Test", "changes": [{ "all": true, "attribute": attribute, "value": 1 }] }]), json!([]))
}

// ---------- The schema and broken files ----------

#[test]
fn the_schema_names_what_a_row_can_change_and_refuses_what_the_reader_does() {
    let schema = schema();
    let mut names: Vec<&str> = Vec::new();
    let mut find = vec![&schema["$defs"]["BuiltInChangeableFile"]];
    while let Some(value) = find.pop() {
        names.extend(value["const"].as_str());
        names.extend(value["enum"].as_array().into_iter().flatten().filter_map(Value::as_str));
        find.extend(value["oneOf"].as_array().into_iter().flatten());
    }
    let mut known: Vec<&str> = Changeable::ALL.iter().map(Changeable::name).collect();
    names.sort_unstable();
    known.sort_unstable();
    assert_eq!(names, known);

    let validator = jsonschema::validator_for(&schema).unwrap();
    let mistakes: [(&str, Value); 11] = [
        ("/scenarios/0/name", json!("S ")),
        ("/scenarios/0/length", json!(5)),
        ("/scenarios/0/observations", json!(0)),
        ("/scenarios/0/runs", json!(5)),
        ("/scenarios/0/changes/0/attribute", json!("path")),
        ("/scenarios/0/changes/0/value", Value::Null),
        ("/scenarios/0/changes/0/object", json!("M1")),
        ("/scenarios/1/changes/0/except/objects", json!("M1")),
        ("/expectations/0/scenarios", json!("Without breakdowns")),
        ("/requests/2/scenarios/0/name", json!("A bad month")),
        ("/requests/1/scenarios/1/replaces", json!(3)),
    ];
    for (pointer, value) in mistakes {
        let mut file = everything();
        let (owner, key) = pointer.rsplit_once('/').unwrap();
        file.pointer_mut(owner).unwrap()[key] = value;
        assert!(crabsim_model::load(&file.to_string()).is_err(), "the reader refuses {pointer}");
        assert!(!validator.is_valid(&file), "the schema refuses {pointer}");
    }
}

#[test]
fn no_wrong_value_in_a_scenario_panics() {
    fn places(value: &Value, at: &str, into: &mut Vec<String>) {
        into.push(at.to_string());
        match value {
            Value::Object(fields) => fields.iter().for_each(|(key, value)| places(value, &format!("{at}/{key}"), into)),
            Value::Array(items) => items.iter().enumerate().for_each(|(index, value)| places(value, &format!("{at}/{index}"), into)),
            _ => {}
        }
    }
    let wrong = [Value::Null, json!("x"), json!(-1), json!(0), json!(1e300), json!({}), json!([null, 3]), json!("+99999%"), json!("999999999d")];
    let file = everything();
    let mut at = Vec::new();
    for part in ["scenarios", "requests", "expectations", "instances", "classes"] {
        places(&file[part], &format!("/{part}"), &mut at);
    }
    for (place, pointer) in at.iter().enumerate() {
        for turn in 0..4 {
            let mut file = file.clone();
            *file.pointer_mut(pointer).unwrap() = wrong[(place + 2 * turn) % wrong.len()].clone();
            let (model, problems) = crabsim_model::load_what_can_be_read(&file.to_string());
            model.scenario_problems();
            model.save();
            if problems.is_empty() {
                model.warnings();
            }
            rename_in_file(&mut file.clone(), Renamed::Scenario, "A bad month", "October");
            rename_in_file(&mut file, Renamed::Class, "Press", "Mill");
            fixed_form(file);
        }
    }
}
