//! Model files at their seam: text in, a model, its problems or a run out.

use crabsim::{demo, ModelDescription, OccurrenceKind, Recording, SimTime, SimulationRun};
use crabsim_model::{load, Attribute, Capacity, Class, ExitStrategy, Instance, Model, Origin, Problem, StartMode, State, TimeBetweenFailures, TimeDistribution};
use serde_json::{json, Value};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

/// The demo model's file, with line endings as crabsim writes them, whatever git did.
fn demo_file() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/demo.json");
    std::fs::read_to_string(path).expect("models/demo.json exists").replace("\r\n", "\n")
}

/// A model file holding these instances. For short tests an instance may list its `successors`,
/// which become connections, numbered in the order they come.
fn file(instances: Value) -> String {
    let (instances, connections) = connected(instances);
    json!({ "format_version": 2, "instances": instances, "connections": connections }).to_string()
}

/// `instances` without their `successors`, and the connections they list: each successor's exit
/// is its place in the list, and each object's entrances follow the order connections come in.
fn connected(mut instances: Value) -> (Value, Value) {
    let mut connections = Vec::new();
    let mut entrances: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for instance in instances.as_array_mut().into_iter().flatten() {
        let Some(fields) = instance.as_object_mut() else { continue };
        let Some(Value::Array(successors)) = fields.remove("successors") else { continue };
        let from = fields["name"].clone();
        for (place, to) in successors.into_iter().enumerate() {
            let entrance = entrances.entry(to.as_str().unwrap_or_default().to_string()).or_default();
            *entrance += 1;
            connections.push(json!({ "from": from, "to": to, "exit": place + 1, "entrance": *entrance }));
        }
    }
    (instances, Value::Array(connections))
}

fn problems(text: &str) -> Vec<Problem> {
    load(text).expect_err("the file has problems")
}

/// Each problem as `pointer: message`, for comparing.
fn found(text: &str) -> Vec<String> {
    problems(text).iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn assert_found(text: &str, pointer: &str, message_part: &str) {
    let found = found(text);
    assert!(
        found.iter().any(|problem| problem.starts_with(&format!("{pointer}: ")) && problem.contains(message_part)),
        "no problem at {pointer} saying {message_part:?} in {found:#?}"
    );
}

/// Everything a run records over `length`, and its state at the end.
fn run_for(description: &ModelDescription, seed: u64, length: SimTime) -> (Vec<crabsim::Occurrence>, crabsim::RunState) {
    let mut run: SimulationRun = description.build(seed);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(length).unwrap());
    (occurrences, run.state())
}

fn built(text: &str) -> ModelDescription {
    load(text).expect("a valid model").to_description()
}

// ---------- The demo model as a file ----------

#[test]
fn the_demo_file_builds_the_same_run_as_the_demo_model() {
    let from_file = built(&demo_file());
    let from_code = demo::model();
    for seed in [0, 7] {
        assert_eq!(run_for(&from_file, seed, secs(86_400)), run_for(&from_code, seed, secs(86_400)), "seed {seed}");
    }
}

#[test]
fn the_demo_file_has_the_demo_models_names_positions_and_connections() {
    let from_file = built(&demo_file());
    let from_code = demo::model();
    assert_eq!(from_file.object_count(), from_code.object_count());
    for id in 0..from_code.object_count() {
        assert_eq!(from_file.kind(id), from_code.kind(id));
        assert_eq!(from_file.name(id), from_code.name(id));
        assert_eq!(from_file.position(id), from_code.position(id));
        assert_eq!(from_file.dimensions(id), from_code.dimensions(id));
        assert_eq!(from_file.successors(id), from_code.successors(id));
    }
}

// ---------- Saving ----------

#[test]
fn the_demo_file_is_in_canonical_form() {
    let text = demo_file();
    assert_eq!(load(&text).unwrap().save(), text);
}

#[test]
fn a_hand_written_file_is_saved_in_canonical_form_and_then_stays_the_same() {
    let text = file(json!([
        { "attributes": { "interval": "90" }, "class": "Source", "name": "In", "successors": ["Out"],
          "position": { "x": 1, "y": 2, "z": 0 } },
        { "name": "Out", "class": "Drain", "successors": [], "attributes": {} },
    ]));
    let saved = load(&text).unwrap().save();
    let expected = r#"{
  "format_version": 4,
  "instances": [
    {
      "name": "In",
      "class": "Source",
      "stream": 0,
      "position": {
        "x": 1.0,
        "y": 2.0
      },
      "attributes": {
        "interval": "00:01:30"
      }
    },
    {
      "name": "Out",
      "class": "Drain",
      "stream": 1
    }
  ],
  "connections": [
    {
      "from": "In",
      "to": "Out",
      "exit": 1,
      "entrance": 1
    }
  ],
  "scenarios": [
    {
      "name": "Without breakdowns",
      "changes": [
        {
          "all": true,
          "attribute": "breakdowns",
          "value": "off"
        }
      ]
    },
    {
      "name": "With breakdowns"
    }
  ]
}
"#;
    assert_eq!(saved, expected);
    assert_eq!(load(&saved).unwrap().save(), saved);
}

#[test]
fn milliseconds_and_days_survive_saving() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "interval": "2d 0:00:01.25" } },
        { "name": "Out", "class": "Drain" },
    ]));
    let saved = load(&text).unwrap().save();
    assert!(saved.contains("\"2d 00:00:01.250\""), "{saved}");
    assert_eq!(load(&saved).unwrap().instances[0].attributes.interval, Some(SimTime::from_millis(2 * 86_400_000 + 1_250)));
}

/// The benchmark's large model: 429 copies of the demo side by side, each with its own names.
fn copies_of_the_demo(copies: usize) -> Model {
    let demo = load(&demo_file()).unwrap();
    let mut model =
        Model { description: Some(format!("{copies} copies of the demo model")), classes: demo.classes.clone(), ..Model::default() };
    for copy in 0..copies {
        let rename = |name: &str| format!("Copy {copy}: {name}");
        for instance in &demo.instances {
            let mut instance: Instance = instance.clone();
            instance.name = rename(&instance.name);
            instance.stream = instance.stream.map(|stream| stream + 100 * copy as u64);
            if let Some(position) = &mut instance.position {
                position.y += 20.0 * copy as f64;
            }
            model.instances.push(instance);
        }
        for connection in &demo.connections {
            let mut connection = connection.clone();
            connection.from = rename(&connection.from);
            connection.to = rename(&connection.to);
            model.connections.push(connection);
        }
    }
    model
}

#[test]
fn the_benchmarks_6006_object_model_round_trips_as_a_file() {
    let model = copies_of_the_demo(429);
    assert_eq!(model.instances.len(), 6_006);
    assert_eq!(model.check(), vec![]);
    let saved = model.save();
    let loaded = load(&saved).unwrap();
    assert_eq!(loaded, model);
    assert_eq!(loaded.save(), saved);
    let (_, state) = run_for(&loaded.to_description(), 0, secs(600));
    assert_eq!(state.objects.len(), 6_006);
}

// ---------- What a file means ----------

#[test]
fn a_dummy_station_passes_mus_on_without_time_passing() {
    let description = built(&file(json!([
        { "name": "In", "class": "Source", "successors": ["Trigger"], "attributes": { "interval": "10" } },
        { "name": "Trigger", "class": "Station", "successors": ["Out"] },
        { "name": "Out", "class": "Drain" },
    ])));
    let (occurrences, _) = run_for(&description, 0, secs(35));
    let left: Vec<(SimTime, u32)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuLeft { mu_id, .. } => Some((o.time, mu_id)),
            _ => None,
        })
        .collect();
    assert_eq!(left, vec![(secs(10), 1), (secs(20), 2), (secs(30), 3)], "each MU leaves the moment the Source lets it go");
}

#[test]
fn a_source_with_an_interval_of_0_waits_for_a_busy_successor() {
    let description = built(&file(json!([
        { "name": "In", "class": "Source", "successors": ["Mill"], "attributes": { "interval": "0" } },
        { "name": "Mill", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "10" } },
        { "name": "Out", "class": "Drain" },
    ])));
    let (_, state) = run_for(&description, 0, secs(100));
    assert_eq!(state.objects[2].statistics.mus_in, 10, "one MU every 10 s, the Mill's pace");
}

#[test]
fn starting_mus_are_numbered_in_file_order() {
    let description = built(&file(json!([
        { "name": "A", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "100", "starting_mus": 1 } },
        { "name": "B", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "100", "starting_mus": 1 } },
        { "name": "C", "class": "Station", "successors": ["Out"], "attributes": { "starting_mus": 0 } },
        { "name": "Out", "class": "Drain" },
    ])));
    let (_, state) = run_for(&description, 0, secs(1));
    let contents: Vec<Vec<u32>> = state.objects.iter().map(|object| object.contents.clone()).collect();
    assert_eq!(contents, vec![vec![1], vec![2], vec![], vec![]]);
}

#[test]
fn names_positions_dimensions_and_descriptions_change_no_result() {
    let plain = load(&demo_file()).unwrap();
    let mut dressed = plain.clone();
    dressed.description = Some("the same model, drawn differently".into());
    for (index, instance) in dressed.instances.iter_mut().enumerate() {
        instance.position = None;
        instance.attributes.dimensions = Some(crabsim::Dimensions { length: 3.0, width: 3.0, height: 1.0, rotation_degrees: 45.0 });
        instance.attributes.description = Some(format!("object {index}"));
    }
    let renamed: Vec<String> = dressed.instances.iter().map(|instance| format!("{} renamed", instance.name)).collect();
    for instance in &mut dressed.instances {
        instance.name = format!("{} renamed", instance.name);
    }
    for connection in &mut dressed.connections {
        connection.from = format!("{} renamed", connection.from);
        connection.to = format!("{} renamed", connection.to);
        connection.description = Some("described, which changes nothing either".into());
    }
    assert!(renamed.iter().all(|name| name.ends_with("renamed")));
    let (plain_run, _) = run_for(&plain.to_description(), 3, secs(86_400));
    let (dressed_run, _) = run_for(&dressed.to_description(), 3, secs(86_400));
    assert_eq!(plain_run, dressed_run);
}

// ---------- Validation ----------

#[test]
fn every_problem_comes_back_at_once_in_file_order() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Nowhere"], "attributes": { "interval": "10" } },
        { "name": "Mill", "class": "Station", "attributes": { "proces_time": "10", "starting_mus": 2 } },
        { "name": "Mill", "class": "Drain", "successors": ["In"] },
        { "name": "B", "class": "Buffer" },
    ]));
    assert_eq!(
        found(&text),
        vec![
            "/instances/1/attributes/proces_time: unknown attribute `proces_time`: did you mean `process_time`?",
            "/instances/1/attributes/starting_mus: it starts with 2 MUs but holds only 1",
            "/instances/2/name: instance 1 already has this name",
            "/connections/0/to: no instance is called `Nowhere`",
            "/connections/1/to: `In` is a Source, which creates MUs and can't take any in",
        ]
    );
}

#[test]
fn a_problem_names_its_instance_and_prints_on_one_line() {
    let text = file(json!([{ "name": "Station 3", "class": "Station", "attributes": { "process_time": "1:75" } }]));
    let problem = &problems(&text)[0];
    assert_eq!(problem.name.as_deref(), Some("Station 3"));
    assert_eq!(
        problem.to_string(),
        "/instances/0/attributes/process_time \"Station 3\": \"1:75\" is not a time, which is written such as \"300s\", \"5min\", \"2h\", \"1:30\", \"8:00:00\", \"2d 06:00:00\" or \"300\" for seconds"
    );
}

#[test]
fn a_time_with_a_unit_it_doesnt_have_or_not_written_as_text_says_so() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "interval": "10m" } },
        { "name": "Mill", "class": "Station", "attributes": { "process_time": 10 } },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_eq!(
        found(&text),
        vec![
            "/instances/0/attributes/interval: \"10m\" is not a time: its unit is s, min, h or d, one to a time, such as \"300s\", \"5min\", \"1.5h\" or \"2d\", or it is written such as \"1:30\", \"8:00:00\", \"2d 06:00:00\" or \"300\" for seconds",
            "/instances/1/attributes/process_time: 10 is not a time: write it as text, such as \"300s\", \"5min\", \"2h\", \"1:30\", \"8:00:00\" or \"2d 06:00:00\"",
        ]
    );
}

#[test]
fn a_time_is_read_in_any_form_and_saved_as_the_window_shows_time() {
    let mut value: Value = serde_json::from_str(&file(json!([
        { "name": "In", "class": "Source", "successors": ["Mill"], "attributes": { "interval": "300s" } },
        { "name": "Mill", "class": "Station", "successors": ["Store"], "attributes": { "process_time": "2min", "failures": [{ "name": "Wear", "availability": 0.9, "repair_time": { "constant": "90s" } }] } },
        { "name": "Store", "class": "Buffer", "successors": ["Out"], "attributes": { "dwelling_time": "1.5h" } },
        { "name": "Out", "class": "Drain" },
    ])))
    .unwrap();
    value["format_version"] = json!(3);
    value["stages"] = json!({ "verification": { "length": "1d", "warm_up": "2h" }, "validation": { "length": "3600" } });
    let model = load(&value.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    let attributes = |at: usize| &saved["instances"][at]["attributes"];
    assert_eq!(attributes(0)["interval"], "00:05:00");
    assert_eq!(attributes(1)["process_time"], "00:02:00");
    assert_eq!(attributes(1)["failures"][0]["repair_time"]["constant"], "00:01:30");
    assert_eq!(attributes(2)["dwelling_time"], "01:30:00");
    assert_eq!((&saved["scenarios"][0]["length"], &saved["scenarios"][0]["warm_up"], &saved["scenarios"][1]["length"]), (&json!("1d 00:00:00"), &json!("02:00:00"), &json!("01:00:00")));
}

#[test]
fn a_name_one_or_two_edits_from_a_known_one_gets_a_did_you_mean() {
    let text = with_classes(
        json!([
            { "name": "CNC mill", "parent": "Statin" },
        ]),
        json!([
            { "name": "In", "class": "Source", "clas": "Source", "attributes": { "interval": "10" } },
            { "name": "Station 2", "class": "Statoin", "successors": ["Out"] },
            { "name": "Station 3", "class": "Station", "successors": ["Otu"], "attributes": { "proces_time": "10" } },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    assert_eq!(
        found(&text),
        vec![
            "/classes/0/parent: unknown class `Statin` (did you mean `Station`?): its attributes weren't checked",
            "/instances/0/clas: unknown field `clas` in an instance: did you mean `class`?",
            "/instances/1/class: unknown class `Statoin` (did you mean `Station`?): its attributes weren't checked",
            "/instances/2/attributes/proces_time: unknown attribute `proces_time`: did you mean `process_time`?",
            "/connections/1/to: no instance is called `Otu`: did you mean `Out`?",
        ]
    );
    // Nothing close: no guess.
    assert_found(&file(json!([{ "name": "M", "class": "Machine" }])), "/instances/0/class", "unknown class `Machine`: its attributes weren't checked");
    assert!(!found(&file(json!([{ "name": "In", "class": "Source", "successors": ["Elsewhere"], "attributes": { "interval": "10" } }]))).iter().any(|problem| problem.contains("did you mean")));
}

#[test]
fn a_file_that_isnt_json_or_has_the_wrong_version_is_refused() {
    assert_found("{ \"format_version\": 2, ", "", "this isn't JSON");
    assert_found(&json!({ "instances": [] }).to_string(), "", "`format_version` is missing");
    assert_found(&json!({ "format_version": 5, "instances": [] }).to_string(), "/format_version", "format version 5 isn't supported");
    assert_found(&json!({ "format_version": 2 }).to_string(), "", "`instances` is missing");
    assert_found(&json!({ "format_version": 2, "instances": [], "seed": 3 }).to_string(), "/seed", "unknown field `seed`");
}

#[test]
fn a_version_1_file_is_refused_with_one_problem_saying_what_changed() {
    let version_1 = json!({ "format_version": 1, "instances": [
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "interval": "10" } },
        { "name": "Out", "class": "Drain" },
    ] });
    let problems = problems(&version_1.to_string());
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert_eq!(problems[0].pointer, "/format_version");
    assert!(problems[0].message.contains("connections are their own list"), "{}", problems[0].message);
}

#[test]
fn names_must_be_present_unique_and_without_spaces_at_either_end() {
    assert_found(&file(json!([{ "class": "Drain" }])), "/instances/0", "`name` is missing");
    assert_found(&file(json!([{ "name": "", "class": "Drain" }])), "/instances/0/name", "can't be empty");
    assert_found(&file(json!([{ "name": " Out", "class": "Drain" }])), "/instances/0/name", "can't start or end with spaces");
    assert_found(&file(json!([{ "name": 3, "class": "Drain" }])), "/instances/0/name", "`name` should be text");
    // Names compare exactly, so these two are different.
    assert!(load(&file(json!([{ "name": "Out", "class": "Drain" }, { "name": "out", "class": "Drain" }]))).is_ok());
}

#[test]
fn values_out_of_range_are_refused() {
    let station = |attributes: Value| file(json!([{ "name": "S", "class": "Station", "attributes": attributes }]));
    let failures = |availability: f64, repair_time: Value| station(json!({ "failures": { "availability": availability, "repair_time": repair_time } }));
    assert_found(&failures(1.0, json!({ "constant": "1:00" })), "/instances/0/attributes/failures/0/availability", "above 0 and below 1");
    assert_found(&failures(0.0, json!({ "constant": "1:00" })), "/instances/0/attributes/failures/0/availability", "above 0 and below 1");
    assert_found(&failures(0.9, json!({ "constant": "0" })), "/instances/0/attributes/failures/0/repair_time/constant", "has to take some time");
    assert_found(&failures(0.9, json!({ "erlang": { "mean": "1:00", "k": 0 } })), "/instances/0/attributes/failures/0/repair_time/erlang/k", "at least 1");
    assert_found(&failures(0.9, json!({ "uniform": { "min": "2:00", "max": "1:00" } })), "/instances/0/attributes/failures/0/repair_time/uniform", "`min` can't be more than `max`");
    assert_found(&failures(0.9, json!({ "constant": "1:00", "normal": { "mean": "1:00", "std": "0" } })), "/instances/0/attributes/failures/repair_time", "exactly one of");
    assert_found(&station(json!({ "dimensions": { "length": 0, "width": 1, "height": 1 } })), "/instances/0/attributes/dimensions/length", "above 0");
    assert_found(&file(json!([{ "name": "B", "class": "Buffer", "attributes": { "capacity": 0 } }])), "/instances/0/attributes/capacity", "at least 1");
    let buffer = |attributes: Value| file(json!([{ "name": "B", "class": "Buffer", "attributes": attributes }]));
    assert_found(&buffer(json!({ "capacity": -2 })), "/instances/0/attributes/capacity", "a whole number from 1, or \"unlimited\"");
    assert_found(&buffer(json!({ "capacity": "lots" })), "/instances/0/attributes/capacity", "a whole number from 1, or \"unlimited\"");
    assert_found(&buffer(json!({ "exit_strategy": "random" })), "/instances/0/attributes/exit_strategy", "\"first_in_first_out\" or \"last_in_first_out\"");
    assert_found(&buffer(json!({ "dwelling_time": 5 })), "/instances/0/attributes/dwelling_time", "is not a time");
    assert_found(&buffer(json!({ "capacity": 2, "starting_mus": 3 })), "/instances/0/attributes/starting_mus", "it starts with 3 MUs but holds only 2");
    assert_found(&buffer(json!({ "starting_mus": 1_000_001 })), "/instances/0/attributes/starting_mus", "at most 1,000,000");
    assert_found(&station(json!({ "dwelling_time": "5" })), "/instances/0/attributes/dwelling_time", "a Station has no attribute `dwelling_time`");
    assert_found(&station(json!({ "starting_mus": -1 })), "/instances/0/attributes/starting_mus", "a whole number");
}

#[test]
fn an_attribute_its_class_doesnt_have_is_refused() {
    let text = file(json!([{ "name": "Out", "class": "Drain", "attributes": { "process_time": "10", "description": "the end" } }]));
    assert_eq!(found(&text), vec!["/instances/0/attributes/process_time: a Drain has no attribute `process_time`"]);
}

#[test]
fn a_value_that_cant_be_read_isnt_also_reported_missing() {
    let text = file(json!([{ "name": "In", "class": "Source", "attributes": { "interval": "soon" } }]));
    assert_eq!(found(&text).len(), 1, "{:#?}", found(&text));
}

/// A file with three instances and exactly these connections.
fn with_connections(connections: Value) -> String {
    json!({ "format_version": 2, "instances": [
        { "name": "In", "class": "Source", "attributes": { "interval": "5" } },
        { "name": "Mill", "class": "Station" },
        { "name": "Out", "class": "Drain" },
    ], "connections": connections })
    .to_string()
}

#[test]
fn illegal_connections_are_refused() {
    let text = with_connections(json!([
        { "from": "In", "to": "Mill", "exit": 1, "entrance": 1 },
        { "from": "In", "to": "Mill", "exit": 2, "entrance": 2 },
        { "from": "Mill", "to": "Mill", "exit": 1, "entrance": 3 },
        { "from": "Mill", "to": "In", "exit": 2, "entrance": 1 },
        { "from": "Out", "to": "Mill", "exit": 1, "entrance": 4 },
        { "from": "Mill", "to": "Elsewhere", "exit": 3, "entrance": 1 },
    ]));
    assert_found(&text, "/connections/1", "connection 0 already connects `In` to `Mill`");
    assert_found(&text, "/connections/2/to", "can't be its own successor");
    assert_found(&text, "/connections/3/to", "`In` is a Source");
    assert_found(&text, "/connections/4/from", "`Out` is a Drain");
    assert_found(&text, "/connections/5/to", "no instance is called `Elsewhere`");
    assert_eq!(problems(&text)[0].name.as_deref(), Some("In → Mill"), "a problem names the connection by its ends");
}

#[test]
fn exits_and_entrances_run_from_1_with_no_gaps_or_repeats() {
    let text = with_connections(json!([
        { "from": "In", "to": "Mill", "exit": 1, "entrance": 1 },
        { "from": "Mill", "to": "Out", "exit": 2, "entrance": 1 },
    ]));
    assert_eq!(found(&text), vec!["/connections/1/exit: 1 connection leads out of `Mill`, so its exits are numbered 1, not 2"]);

    let mut model = Model::default();
    for (name, class) in [("A", "Source"), ("B", "Source"), ("X", "Station"), ("Y", "Station"), ("Out", "Drain")] {
        let mut instance = Instance::new(name, class);
        if class == "Source" {
            instance.attributes.interval = Some(secs(5));
        }
        model.instances.push(instance);
    }
    // The example in ADR 0014: no order of the list gives these four, so both are written.
    for (from, to, exit, entrance) in [("A", "X", 1, 2), ("A", "Y", 2, 1), ("B", "Y", 1, 2), ("B", "X", 2, 1)] {
        model.connections.push(crabsim_model::Connection::new(from, to, exit, entrance));
    }
    model.connect("X", "Out");
    model.connect("Y", "Out");
    assert_eq!(model.check(), vec![]);
    assert_eq!(model.successors("B"), vec!["Y", "X"]);
    assert_eq!(model.predecessors("X"), vec!["B", "A"]);
    assert_eq!(model.predecessors("Out"), vec!["X", "Y"]);

    let mut repeated = model.clone();
    repeated.connections[1].exit = 1;
    repeated.connections[3].entrance = 2;
    let found: Vec<String> = repeated.check().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect();
    assert_eq!(
        found,
        vec![
            "/connections/1/exit: connection 0 out of `A` already has exit 1",
            "/connections/3/entrance: connection 0 into `X` already has entrance 2",
        ]
    );
    for (field, value) in [("exit", json!(0)), ("entrance", json!("first"))] {
        let mut broken = json!({ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 });
        broken[field] = value;
        let text = with_connections(json!([broken, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }]));
        assert_found(&text, &format!("/connections/0/{field}"), "is not a place: write a whole number, 1 or more");
    }
}

#[test]
fn the_list_of_connections_can_come_in_any_order_and_saves_in_one() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["A", "B"], "attributes": { "interval": "5" } },
        { "name": "A", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "8" } },
        { "name": "B", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "9" } },
        { "name": "Out", "class": "Drain" },
    ]));
    let mut shuffled: Value = serde_json::from_str(&text).unwrap();
    shuffled["connections"].as_array_mut().unwrap().reverse();
    let shuffled = shuffled.to_string();
    assert_eq!(load(&shuffled).unwrap().save(), load(&text).unwrap().save());
    assert_eq!(run_for(&built(&shuffled), 1, secs(3_600)), run_for(&built(&text), 1, secs(3_600)));
}

#[test]
fn a_connection_keeps_its_description_and_the_exit_order_is_the_order_mus_are_offered() {
    let model = load(&with_connections(json!([
        { "from": "In", "to": "Out", "exit": 2, "entrance": 2 },
        { "from": "In", "to": "Mill", "exit": 1, "entrance": 1, "description": "via the lift" },
        { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 },
    ])))
    .unwrap();
    assert_eq!(model.connections_out("In")[0].description.as_deref(), Some("via the lift"));
    assert!(model.save().contains("\"description\": \"via the lift\""));
    let description = model.to_description();
    let (mill, out) = (1, 2);
    assert_eq!(description.successors(0), &[mill, out], "Mill first: its exit is 1, though it comes second in the list");
}

#[test]
fn a_source_that_would_create_mus_forever_is_refused() {
    let text = file(json!([
        { "name": "Feeder", "class": "Source", "successors": ["Slow", "Trigger"], "attributes": { "interval": "0" } },
        { "name": "Slow", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "10" } },
        { "name": "Trigger", "class": "Station", "successors": ["Check"] },
        { "name": "Check", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "0" } },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_eq!(
        found(&text),
        vec![
            "/instances/0/attributes/interval: with an interval of 0 this Source reaches Drain `Out` through zero-time objects \
             (Trigger, Check), so nothing ever blocks it and it would create MUs forever without time passing"
        ]
    );
    // A Source's interval is 0 by default, so one placed and connected straight to a Drain is
    // refused until it gets one.
    let default_into_a_drain = file(json!([
        { "name": "Feeder", "class": "Source", "successors": ["Out"] },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_found(&default_into_a_drain, "/instances/0", "reaches Drain `Out`, so nothing ever blocks it");
    let straight_into_a_drain = file(json!([
        { "name": "Feeder", "class": "Source", "successors": ["Out"], "attributes": { "interval": "0" } },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_found(&straight_into_a_drain, "/instances/0/attributes/interval", "reaches Drain `Out`, so nothing ever blocks it");
}

#[test]
fn odd_shapes_are_problems_not_panics() {
    for text in [
        "null",
        "[]",
        "{\"format_version\": 2, \"instances\": {}}",
        "{\"format_version\": 2, \"instances\": [null, 3, []]}",
        "{\"format_version\": 2, \"instances\": [{\"name\": \"A\", \"class\": \"Station\", \"attributes\": [], \"position\": 3}]}",
        "{\"format_version\": 2, \"instances\": [{\"name\": \"A\", \"class\": \"Station\", \"attributes\": {\"failures\": {\"repair_time\": {}}, \"dimensions\": {}}}]}",
        "{\"format_version\": 2, \"classes\": 3, \"instances\": []}",
        "{\"format_version\": 2, \"instances\": [], \"connections\": 3}",
        "{\"format_version\": 2, \"instances\": [], \"connections\": [null, 3, {\"from\": 1, \"exit\": -1}]}",
    ] {
        assert!(!problems(text).is_empty(), "{text}");
    }
}

#[test]
fn problems_can_be_sent_as_json() {
    let text = file(json!([{ "name": "Out", "class": "Drain", "successors": ["Out"] }]));
    let as_json = serde_json::to_value(problems(&text)).unwrap();
    assert_eq!(as_json, json!([{ "pointer": "/connections/0/to", "name": "Out → Out", "message": "an object can't be its own successor" }]));
}

// ---------- Classes and inheritance ----------

/// A file with these classes and instances.
fn with_classes(classes: Value, instances: Value) -> String {
    let (instances, connections) = connected(instances);
    json!({ "format_version": 2, "classes": classes, "instances": instances, "connections": connections }).to_string()
}

/// Mills: a Mill, a CNC mill derived from it, and instances of both.
fn mills() -> String {
    with_classes(
        json!([
            // A child may come before its parent.
            { "name": "CNC mill", "parent": "Mill", "attributes": { "process_time": "45", "description": "5-axis" } },
            { "name": "Mill", "parent": "Station", "attributes": {
                "process_time": "30",
                "failures": { "availability": 0.95, "repair_time": { "constant": "2:00" } } } },
        ]),
        json!([
            { "name": "In", "class": "Source", "successors": ["A", "B", "C"], "attributes": { "interval": "5" } },
            { "name": "A", "class": "CNC mill", "successors": ["Out"] },
            { "name": "B", "class": "CNC mill", "successors": ["Out"], "attributes": { "process_time": "50" } },
            { "name": "C", "class": "Mill", "successors": ["Out"] },
            { "name": "Out", "class": "Drain" },
        ]),
    )
}

#[test]
fn values_are_inherited_through_a_chain_of_classes_and_say_where_they_come_from() {
    let model = load(&mills()).unwrap();
    let class = |name: &str| Origin::Class(name.to_string());

    let a = model.resolve(1).unwrap();
    assert_eq!(a.built_in, "Station");
    assert_eq!(a.attributes.process_time, Some(secs(45)));
    assert_eq!(a.origin(Attribute::ProcessTime), &class("CNC mill"));
    assert_eq!(a.attributes.failures.as_ref().map(|f| f[0].availability), Some(Some(0.95)));
    assert_eq!(a.origin(Attribute::Failures), &class("Mill"));
    assert_eq!(a.attributes.description.as_deref(), Some("5-axis"));
    assert_eq!(a.attributes.starting_mus, Some(0));
    assert_eq!(a.origin(Attribute::StartingMus), &Origin::BuiltIn);
    assert_eq!(a.origin(Attribute::Dimensions), &Origin::BuiltIn);

    let b = model.resolve(2).unwrap();
    assert_eq!((b.attributes.process_time, b.origin(Attribute::ProcessTime)), (Some(secs(50)), &Origin::Instance), "set here, so cut");
    assert_eq!(b.origin(Attribute::Failures), &class("Mill"), "cut only for what it sets");

    let c = model.resolve(3).unwrap();
    assert_eq!((c.attributes.process_time, c.origin(Attribute::ProcessTime)), (Some(secs(30)), &class("Mill")));
    assert_eq!((c.attributes.description.clone(), c.origin(Attribute::Description)), (None, &Origin::BuiltIn));
}

#[test]
fn a_class_change_reaches_exactly_the_instances_that_inherit_it() {
    // 20 CNC mills, of which two set their own process time.
    let mut instances = vec![json!({ "name": "In", "class": "Source", "attributes": { "interval": "1" },
        "successors": (0..20).map(|i| format!("Mill {i}")).collect::<Vec<_>>() })];
    for i in 0..20 {
        let own = if i == 3 || i == 11 { json!({ "process_time": "7" }) } else { json!({}) };
        instances.push(json!({ "name": format!("Mill {i}"), "class": "CNC mill", "successors": ["Out"], "attributes": own }));
    }
    instances.push(json!({ "name": "Out", "class": "Drain" }));
    let classes = json!([{ "name": "CNC mill", "parent": "Station", "attributes": { "process_time": "45" } }]);
    let mut model = load(&with_classes(classes, json!(instances))).unwrap();

    model.classes[0].attributes.process_time = Some(secs(60));

    let mut run = model.to_description().build(0);
    run.init().unwrap();
    let times: Vec<u64> = run.state().objects[1..=20].iter().map(|o| o.process_time.unwrap().as_secs()).collect();
    let expected: Vec<u64> = (0..20).map(|i| if i == 3 || i == 11 { 7 } else { 60 }).collect();
    assert_eq!(times, expected);
}

#[test]
fn a_value_nobody_set_is_the_built_in_default() {
    let classes = json!([{ "name": "Store", "parent": "Buffer", "attributes": { "capacity": 5 } }]);
    let instances = json!([{ "name": "Shelf", "class": "Store" }]);
    let model = load(&with_classes(classes, instances)).unwrap();
    assert_eq!(model.resolve(0).unwrap().attributes.capacity, Some(Capacity::Limited(5)));
    assert_eq!(model.resolve(0).unwrap().origin(Attribute::Capacity), &Origin::Class("Store".into()));
    // A Buffer nobody gave a capacity has no limit.
    let unset = with_classes(json!([{ "name": "Store", "parent": "Buffer" }]), json!([{ "name": "Shelf", "class": "Store" }]));
    let model = load(&unset).unwrap();
    let shelf = model.resolve(0).unwrap();
    assert_eq!(shelf.attributes.capacity, Some(Capacity::Unlimited));
    assert_eq!(shelf.origin(Attribute::Capacity), &Origin::BuiltIn);
    assert_eq!((shelf.attributes.dwelling_time, shelf.attributes.exit_strategy, shelf.attributes.starting_mus), (Some(SimTime::ZERO), Some(ExitStrategy::FirstInFirstOut), Some(0)));
    // A Source's interval is 0 by default.
    let source = with_classes(json!([]), json!([{ "name": "In", "class": "Source" }]));
    let model = load(&source).unwrap();
    assert_eq!(model.resolve(0).unwrap().attributes.interval, Some(SimTime::ZERO));
    assert_eq!(model.resolve(0).unwrap().origin(Attribute::Interval), &Origin::BuiltIn);
}

#[test]
fn class_problems_are_reported_with_the_class() {
    let text = with_classes(
        json!([
            { "name": "Loop A", "parent": "Loop B" },
            { "name": "Loop B", "parent": "Loop A" },
            { "name": "Orphan", "parent": "Nothing" },
            { "name": "Station", "parent": "Station" },
            { "name": "Exit", "parent": "Drain", "attributes": { "process_time": "10" } },
            { "name": "Exit", "parent": "Drain" },
            { "name": "Flaky", "parent": "Station", "attributes": { "failures": { "availability": 1.5, "repair_time": { "constant": "1:00" } } } },
            { "name": " Padded", "parent": "Station" },
        ]),
        json!([
            { "name": "L", "class": "Loop A" },
            { "name": "M", "class": "Machine" },
        ]),
    );
    assert_eq!(
        found(&text),
        vec![
            "/classes/0/parent: the classes derive from each other in a circle: Loop A \u{2192} Loop B \u{2192} Loop A",
            "/classes/1/parent: the classes derive from each other in a circle: Loop B \u{2192} Loop A \u{2192} Loop B",
            "/classes/2/parent: unknown class `Nothing`: its attributes weren't checked",
            "/classes/3/parent: a class named `Station` is this model's own values for the built-in class, so it has no parent",
            "/classes/4/attributes/process_time: a Drain has no attribute `process_time`",
            "/classes/5/name: class 4 already has this name",
            "/classes/6/attributes/failures/0/availability: an availability must be above 0 and below 1, not 1.5: leave out `failures` for one that never fails",
            "/classes/7/name: a name can't start or end with spaces",
            "/instances/1/class: unknown class `Machine`: its attributes weren't checked",
        ]
    );
    assert_eq!(problems(&text)[0].name.as_deref(), Some("Loop A"));
}

#[test]
fn a_class_named_like_a_built_in_is_the_models_own_values_for_it() {
    let text = with_classes(
        json!([
            { "name": "Station", "attributes": { "process_time": "10", "description": "ours" } },
            { "name": "Mill", "parent": "Station", "attributes": { "process_time": "45" } },
            { "name": "Station", "attributes": { "starting_mus": 1 } },
        ]),
        json!([{ "name": "M", "class": "Mill" }, { "name": "S", "class": "Station" }]),
    );
    assert_eq!(found(&text), vec!["/classes/2/name: class 0 already has this name"]);
    let text = with_classes(
        json!([
            { "name": "Station", "attributes": { "process_time": "10", "description": "ours" } },
            { "name": "Mill", "parent": "Station", "attributes": { "process_time": "45" } },
        ]),
        json!([{ "name": "M", "class": "Mill" }, { "name": "S", "class": "Station" }]),
    );
    let model = load(&text).unwrap();
    // An instance of the built-in class, and one of a class derived from it, both inherit it.
    let station = model.resolve(1).unwrap();
    assert_eq!(station.attributes.process_time, Some(secs(10)));
    assert_eq!(station.origin(Attribute::ProcessTime), &Origin::Class("Station".to_string()));
    let mill = model.resolve(0).unwrap();
    assert_eq!(mill.attributes.process_time, Some(secs(45)));
    assert_eq!(mill.attributes.description.as_deref(), Some("ours"));
    assert_eq!(mill.origin(Attribute::Description), &Origin::Class("Station".to_string()));
    assert_eq!(model.chain("Mill").map(|(chain, built_in)| (chain.len(), built_in)), Some((2, "Station")));
    // Saved without a parent, and read back the same.
    let saved = model.save();
    assert!(saved.contains("\"name\": \"Station\",
      \"attributes\""), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    // Its attributes are checked against the built-in class it refines.
    let wrong = with_classes(json!([{ "name": "Drain", "attributes": { "process_time": "10" } }]), json!([]));
    assert_eq!(found(&wrong), vec!["/classes/0/attributes/process_time: a Drain has no attribute `process_time`"]);
}

#[test]
fn a_distribution_strategy_is_read_inherited_as_a_whole_and_saved() {
    use crabsim_model::{DistributionStrategy, WeightedStrategy};
    use crabsim::distribution::{Order, Rank};
    let text = with_classes(
        json!([
            { "name": "Router", "parent": "Station", "attributes": { "distribution": { "weighted": { "by": "process_time", "order": "largest", "drains": ["Out"] } } } },
        ]),
        json!([
            { "name": "R", "class": "Router" },
            { "name": "Plain", "class": "Router", "attributes": { "distribution": "round_robin" } },
            { "name": "S", "class": "Station" },
        ]),
    );
    let model = load(&text).unwrap();
    let router = DistributionStrategy::Weighted(WeightedStrategy {
        by: Attribute::ProcessTime,
        order: Order::Largest,
        rank: Rank::Route,
        drains: Some(vec!["Out".into()]),
    });
    assert_eq!(model.resolve(0).unwrap().attributes.distribution, Some(router));
    assert_eq!(model.resolve(0).unwrap().origin(Attribute::Distribution), &Origin::Class("Router".into()));
    assert_eq!(model.resolve(1).unwrap().attributes.distribution, Some(DistributionStrategy::RoundRobin), "replaced as a whole");
    assert_eq!(model.resolve(2).unwrap().attributes.distribution, None, "round robin by default");
    // Saved with its defaults written out, and read back the same.
    let saved = model.save();
    assert!(saved.contains(r#""rank": "route""#), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
}

#[test]
fn a_distribution_is_checked_where_it_is_set() {
    let text = with_classes(
        json!([]),
        json!([
            { "name": "A", "class": "Station", "attributes": { "distribution": "random" } },
            { "name": "B", "class": "Station", "attributes": { "distribution": { "weighted": { "by": "proces_time" } } } },
            { "name": "C", "class": "Station", "attributes": { "distribution": { "weighted": { "by": "process_time", "order": "most", "drains": [] } } } },
            { "name": "D", "class": "Drain", "attributes": { "distribution": "round_robin" } },
            { "name": "E", "class": "Station", "attributes": { "distribution": { "weighted": { "by": "interval", "drains": ["Nowhere"] } } } },
        ]),
    );
    let found = found(&text);
    assert!(found[0].starts_with("/instances/0/attributes/distribution: unknown distribution `random`"), "{found:#?}");
    assert!(found[1].contains("/instances/1/attributes/distribution/weighted/by") && found[1].contains("did you mean `process_time`"), "{found:#?}");
    assert!(found.iter().any(|problem| problem.contains("/instances/2/attributes/distribution/weighted/order: `order` is `smallest` or `largest`")), "{found:#?}");
    assert!(found.iter().any(|problem| problem.contains("/instances/2/attributes/distribution/weighted/drains: a list of drains can't be empty")), "{found:#?}");
    assert!(found.iter().any(|problem| problem == "/instances/3/attributes/distribution: a Drain has no attribute `distribution`"), "{found:#?}");
    assert!(!found.iter().any(|problem| problem.starts_with("/instances/4")), "a Drain list naming one that isn't there is only a warning: {found:#?}");
}

#[test]
fn a_weighted_distribution_reaches_the_run() {
    // In into Split, which sends to Fast (2 s) then Slow (30 s) then Out, or to Mid (10 s) then
    // Out: the lightest route is through Mid.
    let text = file(json!([
        { "name": "In", "class": "Source", "attributes": { "interval": "20" } },
        { "name": "Split", "class": "Station", "attributes": { "distribution": { "weighted": { "by": "process_time" } } } },
        { "name": "Fast", "class": "Station", "attributes": { "process_time": "2" } },
        { "name": "Slow", "class": "Station", "attributes": { "process_time": "30" } },
        { "name": "Mid", "class": "Station", "attributes": { "process_time": "10" } },
        { "name": "Out", "class": "Drain" },
    ]));
    let mut model = load(&text).unwrap();
    for (from, to) in [("In", "Split"), ("Split", "Fast"), ("Split", "Mid"), ("Fast", "Slow"), ("Slow", "Out"), ("Mid", "Out")] {
        model.connect(from, to);
    }
    let description = model.to_description();
    assert_eq!(description.ranking(1).unwrap().groups, vec![vec![1], vec![0]], "Mid, the second exit, first");
    let (_, state) = run_for(&description, 0, secs(3600));
    assert_eq!(state.objects[2].statistics.mus_in, 0, "nothing to Fast");
    assert_eq!(state.objects[4].statistics.mus_in, 180);
}

#[test]
fn classes_and_instances_are_separate_namespaces() {
    let text = with_classes(json!([{ "name": "Out", "parent": "Drain" }]), json!([{ "name": "Out", "class": "Out" }]));
    assert!(load(&text).is_ok());
}

#[test]
fn the_endless_source_check_follows_inherited_values() {
    let text = with_classes(
        json!([
            { "name": "Feeder", "parent": "Source", "attributes": { "interval": "0" } },
            { "name": "Trigger", "parent": "Station" },
        ]),
        json!([
            { "name": "In", "class": "Feeder", "successors": ["T"] },
            { "name": "T", "class": "Trigger", "successors": ["Out"] },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    assert_found(&text, "/instances/0", "reaches Drain `Out` through zero-time objects (T)");
}

#[test]
fn a_model_with_classes_round_trips() {
    let model = load(&mills()).unwrap();
    let saved = model.save();
    assert!(saved.find("\"classes\"").unwrap() < saved.find("\"instances\"").unwrap(), "classes are saved first");
    assert_eq!(load(&saved).unwrap(), model, "the classes keep the order they were written in");
    assert_eq!(load(&saved).unwrap().save(), saved);
}

#[test]
fn a_class_built_in_code_is_checked_like_one_in_a_file() {
    let mut model = Model::default();
    model.classes.push(Class::new("Mill", "Station"));
    model.instances.push(Instance::new("A", "Mill"));
    assert_eq!(model.check(), vec![]);
    model.classes[0].parent = "Mill".into();
    assert_eq!(model.check().len(), 1);
}

// ---------- Streams ----------

fn streams(text: &str) -> Vec<u64> {
    load(text).expect("valid").instances.iter().map(|instance| instance.stream.expect("loading gives every instance a stream")).collect()
}

#[test]
fn a_file_without_streams_numbers_its_instances_by_place_so_old_results_stay() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Work"], "attributes": { "interval": "10" } },
        { "name": "Work", "class": "Station", "successors": ["Out"] },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_eq!(streams(&text), [0, 1, 2]);
    let saved = load(&text).unwrap().save();
    assert!(saved.contains("\"stream\": 1"), "saving writes every stream: {saved}");
    assert_eq!(streams(&saved), [0, 1, 2]);
}

#[test]
fn an_instance_without_a_stream_gets_one_more_than_the_highest() {
    let text = file(json!([
        { "name": "In", "class": "Source", "stream": 5, "successors": ["A"], "attributes": { "interval": "10" } },
        { "name": "A", "class": "Station", "successors": ["B"] },
        { "name": "B", "class": "Station", "stream": 2, "successors": ["Out"] },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_eq!(streams(&text), [5, 6, 2, 7]);
}

#[test]
fn two_instances_with_one_stream_or_a_stream_that_isnt_a_number_are_problems() {
    let text = file(json!([
        { "name": "In", "class": "Source", "stream": 4, "successors": ["Out"], "attributes": { "interval": "10" } },
        { "name": "Out", "class": "Drain", "stream": 4 },
        { "name": "Odd", "class": "Drain", "stream": -1 },
    ]));
    assert_found(&text, "/instances/1/stream", "instance 0 already has stream 4");
    assert_found(&text, "/instances/2/stream", "a whole number, 0 or more");
}

#[test]
fn a_stations_random_numbers_follow_its_stream_through_a_file() {
    let failures = |instances: Value| {
        let description = built(&file(instances));
        let mut run = description.build(3);
        run.init().unwrap();
        run.advance_to(secs(86_400)).unwrap();
        let state = run.state();
        state.objects.iter().zip(0..).find(|(_, id)| description.name(*id) == Some("Mill")).unwrap().0.statistics.failures
    };
    let mill = json!({ "name": "Mill", "class": "Station", "stream": 9, "successors": ["Out"],
        "attributes": { "process_time": "5", "failures": { "availability": 0.8, "repair_time": { "erlang": { "mean": "20", "k": 2 } } } } });
    let alone = failures(json!([
        { "name": "In", "class": "Source", "stream": 0, "successors": ["Mill"], "attributes": { "interval": "10" } },
        mill.clone(),
        { "name": "Out", "class": "Drain", "stream": 1 },
    ]));
    let with_one_in_front = failures(json!([
        { "name": "In", "class": "Source", "stream": 0, "successors": ["Pass"], "attributes": { "interval": "10" } },
        { "name": "Pass", "class": "Station", "stream": 2, "successors": ["Mill"] },
        mill,
        { "name": "Out", "class": "Drain", "stream": 1 },
    ]));
    assert!(alone > 10, "{alone}");
    assert_eq!(with_one_in_front, alone, "the Mill moved to another place but kept its stream");
}

// ---------- State notes ----------

/// A robot class noting what Blocked means for it, an instance of it with its own note on Failed,
/// and another that inherits the class's notes.
fn robots() -> String {
    with_classes(
        json!([{ "name": "Robot", "parent": "Station", "attributes": {
            "process_time": "30",
            "state_notes": { "blocked": "waits for the conveyor to clear", "busy": "welding" } } }]),
        json!([
            { "name": "In", "class": "Source", "successors": ["R1", "R2"], "attributes": { "interval": "5", "state_notes": { "blocked": "the pallet store is full" } } },
            { "name": "R1", "class": "Robot", "successors": ["Out"], "attributes": { "state_notes": { "failed": "the gripper needs changing" } } },
            { "name": "R2", "class": "Robot", "successors": ["Out"] },
            { "name": "Out", "class": "Drain" },
        ]),
    )
}

#[test]
fn state_notes_are_inherited_as_a_whole_and_an_instance_can_set_its_own() {
    let model = load(&robots()).unwrap();
    let notes = |index: usize| {
        let resolved = model.resolve(index).unwrap();
        let notes: Vec<(&'static str, String)> =
            resolved.attributes.state_notes.clone().unwrap_or_default().into_iter().map(|(state, note)| (state.name(), note)).collect();
        (notes, resolved.origin(Attribute::StateNotes).clone())
    };
    assert_eq!(notes(2), (vec![("busy", "welding".to_string()), ("blocked", "waits for the conveyor to clear".to_string())], Origin::Class("Robot".into())));
    assert_eq!(notes(1), (vec![("failed", "the gripper needs changing".to_string())], Origin::Instance), "set here, so the class's notes are cut");
    assert_eq!(notes(3), (vec![], Origin::BuiltIn), "a Drain with none");
}

#[test]
fn state_notes_survive_saving_and_change_no_result() {
    let model = load(&robots()).unwrap();
    let saved = model.save();
    assert!(saved.contains("the gripper needs changing"), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    let plain = robots().replace(r#","state_notes":{"blocked":"the pallet store is full"}"#, "");
    assert_ne!(plain, robots(), "the note was taken out");
    assert_eq!(run_for(&built(&robots()), 3, secs(3_600)), run_for(&built(&plain), 3, secs(3_600)));
}

#[test]
fn a_note_on_forced_failure_reads_as_stopped_and_is_saved_as_stopped() {
    // "forced_failure" was Stopped's name before ADR 0020, so files written then keep working.
    let old = robots().replace(r#""failed":"the gripper needs changing""#, r#""forced_failure":"someone pressed the red button""#);
    assert_ne!(old, robots(), "the note was replaced");
    let model = load(&old).unwrap();
    let notes = model.resolve(1).unwrap().attributes.state_notes.clone().unwrap_or_default();
    assert_eq!(notes.get(&State::Stopped).map(String::as_str), Some("someone pressed the red button"));
    let saved = model.save();
    assert!(saved.contains(r#""stopped""#) && !saved.contains("forced_failure"), "{saved}");
}

#[test]
fn a_state_note_must_name_a_state_its_object_can_be_in_and_say_something() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "interval": "5", "state_notes": { "holding": "never", "blokked": "typo" } } },
        { "name": "Out", "class": "Drain", "attributes": { "state_notes": { "idle": "", "busy": 3 } } },
    ]));
    assert_eq!(
        found(&text),
        vec![
            "/instances/0/attributes/state_notes/blokked: unknown state `blokked`: did you mean `blocked`?",
            "/instances/0/attributes/state_notes/holding: a Source is never holding",
            "/instances/1/attributes/state_notes/busy: this should be text",
            "/instances/1/attributes/state_notes/idle: a note can't be empty: leave the state out instead",
        ]
    );
}

// ---------- Buffers ----------

/// A Station starting with an MU and a stack starting with two feed a slow Station.
fn stacked() -> String {
    with_classes(
        json!([{ "name": "Stack", "parent": "Buffer", "attributes": { "exit_strategy": "last_in_first_out", "dwelling_time": "0:04", "capacity": -1 } }]),
        json!([
            { "name": "Pre", "class": "Station", "successors": ["Pile"], "attributes": { "process_time": "1", "starting_mus": 1 } },
            { "name": "Pile", "class": "Stack", "successors": ["Slow"], "attributes": { "starting_mus": 2 } },
            { "name": "Slow", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "10" } },
            { "name": "Out", "class": "Drain" },
        ]),
    )
}

#[test]
fn a_buffers_attributes_are_read_inherited_saved_and_built() {
    let model = load(&stacked()).unwrap();
    let pile = model.resolve(1).unwrap();
    assert_eq!(pile.attributes.capacity, Some(Capacity::Unlimited));
    assert_eq!(pile.attributes.exit_strategy, Some(ExitStrategy::LastInFirstOut));
    assert_eq!(pile.attributes.dwelling_time, Some(secs(4)));
    assert_eq!(pile.origin(Attribute::ExitStrategy), &Origin::Class("Stack".into()));
    assert_eq!(pile.origin(Attribute::StartingMus), &Origin::Instance);
    let saved = model.save();
    assert!(saved.contains(r#""capacity": "unlimited""#), "-1 is saved as \"unlimited\": {saved}");
    assert!(saved.contains(r#""exit_strategy": "last_in_first_out""#) && saved.contains(r#""dwelling_time": "00:00:04""#), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved, "canonical");

    // Starting MUs are numbered in file order: 1 in Pre, 2 and 3 in Pile, which entered in that
    // order. At 4 their dwelling time is over, and the stack passes on the newest that may leave.
    let (occurrences, _) = run_for(&model.to_description(), 0, secs(100));
    let into_slow: Vec<(u32, u64)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            crabsim::OccurrenceKind::MuMoved { mu_id, to: 2, .. } => Some((mu_id, o.time.as_secs())),
            _ => None,
        })
        .collect();
    assert_eq!(into_slow, [(3, 4), (1, 14), (2, 24)], "MU 1 came in at 1 and may leave from 5");
}

#[test]
fn a_buffer_is_holding_not_busy_in_state_notes() {
    let buffer = |notes: Value| file(json!([{ "name": "B", "class": "Buffer", "attributes": { "state_notes": notes } }]));
    assert!(load(&buffer(json!({ "holding": "cooling down", "blocked": "the oven is full", "idle": "empty" }))).is_ok());
    assert_found(&buffer(json!({ "busy": "cooling down" })), "/instances/0/attributes/state_notes/busy", "a Buffer is never busy");
    let station = file(json!([{ "name": "S", "class": "Station", "attributes": { "state_notes": { "holding": "no" } } }]));
    assert_found(&station, "/instances/0/attributes/state_notes/holding", "a Station is never holding");
}

#[test]
fn a_source_with_an_interval_of_0_must_not_reach_a_buffer_with_no_limit() {
    let line = |buffer: Value| {
        file(json!([
            { "name": "Feeder", "class": "Source", "successors": ["Gate"], "attributes": { "interval": "0" } },
            { "name": "Gate", "class": "Station", "successors": ["Store"] },
            { "name": "Store", "class": "Buffer", "successors": ["Slow"], "attributes": buffer },
            { "name": "Slow", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "10" } },
            { "name": "Out", "class": "Drain" },
        ]))
    };
    assert_eq!(
        found(&line(json!({ "dwelling_time": "1:00" }))),
        vec![
            "/instances/0/attributes/interval: with an interval of 0 this Source reaches `Store`, a Buffer with no limit, through zero-time \
             objects (Gate), so nothing ever blocks it and it would create MUs forever without time passing"
        ]
    );
    // With a capacity it fills, and then the Source waits.
    let model = load(&line(json!({ "capacity": 3 }))).unwrap();
    let (_, state) = run_for(&model.to_description(), 0, secs(100));
    assert_eq!(state.objects[2].contents.len(), 3);
    // A Buffer with a capacity and no dwelling time is itself a zero-time object on the way.
    let through = file(json!([
        { "name": "Feeder", "class": "Source", "successors": ["Store"], "attributes": { "interval": "0" } },
        { "name": "Store", "class": "Buffer", "successors": ["Out"], "attributes": { "capacity": 3 } },
        { "name": "Out", "class": "Drain" },
    ]));
    assert_found(&through, "/instances/0/attributes/interval", "reaches Drain `Out` through zero-time objects (Store)");
    let dwelling = through.replace(r#""capacity":3"#, r#""capacity":3,"dwelling_time":"5""#);
    assert_ne!(dwelling, through);
    assert!(load(&dwelling).is_ok(), "MUs stay 5 s, so it fills");
}

#[test]
fn a_buffer_with_no_limit_that_fills_faster_than_it_empties_gets_a_warning() {
    let line = |interval: &str, buffer: Value| {
        file(json!([
            { "name": "In", "class": "Source", "successors": ["Store"], "attributes": { "interval": interval } },
            { "name": "Store", "class": "Buffer", "successors": ["Slow"], "attributes": buffer },
            { "name": "Slow", "class": "Station", "successors": ["Out"], "attributes": { "process_time": "10" } },
            { "name": "Out", "class": "Drain" },
        ]))
    };
    let warnings = |text: String| -> Vec<String> { load(&text).unwrap().warnings().iter().map(|w| format!("{}: {}", w.pointer, w.message)).collect() };
    assert_eq!(
        warnings(line("5", json!({}))),
        vec![
            "/instances/1: it has no limit and can get 720 MUs an hour but pass on only 360, so it would grow for as long as the run lasts: \
             give it a capacity, or make sure that is meant"
        ]
    );
    assert_eq!(warnings(line("5", json!({ "capacity": "unlimited" })))[0].split(':').next(), Some("/instances/1/attributes/capacity"));
    assert_eq!(warnings(line("5", json!({ "capacity": 50 }))), Vec::<String>::new(), "it has a limit");
    assert_eq!(warnings(line("10", json!({}))), Vec::<String>::new(), "it empties as fast as it fills");
    let two_at_once = line("5", json!({})).replace(r#""process_time":"10""#, r#""process_time":"10","capacity":2"#);
    assert!(two_at_once.contains(r#""capacity":2"#));
    assert_eq!(warnings(two_at_once), Vec::<String>::new(), "a Station of capacity 2 passes on 720 an hour");
}

#[test]
fn a_buffers_histogram_bar_width_is_read_saved_built_and_checked() {
    let buffer = |attributes: Value| file(json!([{ "name": "B", "class": "Buffer", "attributes": attributes }]));
    let model = load(&buffer(json!({ "histogram_bar_width": 5 }))).unwrap();
    assert_eq!(model.resolve(0).unwrap().attributes.histogram_bar_width, Some(5));
    assert_eq!(load(&buffer(json!({}))).unwrap().resolve(0).unwrap().attributes.histogram_bar_width, None, "automatic");
    let saved = model.save();
    assert!(saved.contains(r#""histogram_bar_width": 5"#), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    let mut run = model.to_description().build(0);
    run.init().unwrap();
    assert_eq!(run.state().objects[0].fill.as_ref().unwrap().histogram.width, 5);
    assert_found(&buffer(json!({ "histogram_bar_width": 0 })), "/instances/0/attributes/histogram_bar_width", "at least 1 MU");
    assert_found(&buffer(json!({ "histogram_bar_width": "wide" })), "/instances/0/attributes/histogram_bar_width", "whole number");
    let station = file(json!([{ "name": "S", "class": "Station", "attributes": { "histogram_bar_width": 2 } }]));
    assert_found(&station, "/instances/0/attributes/histogram_bar_width", "a Station has no attribute");
}

// ---------- Interruptions of every type (spec issue 122) ----------

#[test]
fn a_source_buffer_or_drain_can_have_failures_and_they_fail() {
    let failures = json!({ "availability": 0.8, "repair_time": { "constant": "0:30" } });
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Store"], "attributes": { "interval": "1", "failures": failures } },
        { "name": "Store", "class": "Buffer", "successors": ["Out"], "attributes": { "failures": failures } },
        { "name": "Out", "class": "Drain", "attributes": { "failures": failures } },
    ]));
    let model = load(&text).unwrap();
    assert_eq!(load(&model.save()).unwrap(), model, "saved and read again");
    let mut run = model.to_description().build(2);
    run.init().unwrap();
    run.advance_to(secs(100_000)).unwrap();
    let state = run.state();
    for object in &state.objects {
        assert!(object.statistics.failures > 100, "object {} failed {} times", object.id, object.statistics.failures);
    }
    let bad = file(json!([{ "name": "Out", "class": "Drain", "attributes": { "failures": { "availability": 1.5, "repair_time": { "constant": "0:30" } } } }]));
    assert_found(&bad, "/instances/0/attributes/failures/0/availability", "above 0 and below 1");
}

#[test]
fn a_buffers_dwelling_in_a_stop_is_read_saved_built_and_checked() {
    let buffer = |attributes: Value| file(json!([{ "name": "B", "class": "Buffer", "attributes": attributes }]));
    let model = load(&buffer(json!({ "stop_freezes_dwelling": true }))).unwrap();
    assert_eq!(model.resolve(0).unwrap().attributes.stop_freezes_dwelling, Some(true));
    let saved = model.save();
    assert!(saved.contains(r#""stop_freezes_dwelling": true"#), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    assert_found(&buffer(json!({ "stop_freezes_dwelling": "yes" })), "/instances/0/attributes/stop_freezes_dwelling", "true or false");
    let station = file(json!([{ "name": "S", "class": "Station", "attributes": { "stop_freezes_dwelling": true } }]));
    assert_found(&station, "/instances/0/attributes/stop_freezes_dwelling", "a Station has no attribute");
}

#[test]
fn every_type_has_notes_for_its_interruptions() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "interval": "5", "state_notes": { "paused": "the supplier's break" } } },
        { "name": "Out", "class": "Drain", "attributes": { "state_notes": { "failed": "the dock is jammed", "stopped": "loading by hand" } } },
    ]));
    assert!(load(&text).is_ok(), "{:?}", load(&text).err());
}

// ---------- Station capacity ----------

/// An oven of capacity 3 with batch start, inherited from a class, starting with 2 MUs, fed by a
/// Station starting with one.
fn oven_line() -> String {
    with_classes(
        json!([{ "name": "Oven", "parent": "Station", "attributes": { "capacity": 3, "start": "batch", "process_time": "0:20" } }]),
        json!([
            { "name": "Pre", "class": "Station", "successors": ["Bake"], "attributes": { "process_time": "5", "starting_mus": 1 } },
            { "name": "Bake", "class": "Oven", "successors": ["Out"], "attributes": { "starting_mus": 2 } },
            { "name": "Out", "class": "Drain" },
        ]),
    )
}

#[test]
fn a_stations_capacity_and_start_are_read_inherited_saved_and_built() {
    let model = load(&oven_line()).unwrap();
    let bake = model.resolve(1).unwrap();
    assert_eq!(bake.attributes.capacity, Some(Capacity::Limited(3)));
    assert_eq!(bake.attributes.start, Some(StartMode::Batch));
    assert_eq!(bake.origin(Attribute::Start), &Origin::Class("Oven".into()));
    let pre = model.resolve(0).unwrap();
    assert_eq!((pre.attributes.capacity, pre.attributes.start), (Some(Capacity::Limited(1)), Some(StartMode::Individual)), "the defaults");
    assert_eq!(pre.origin(Attribute::Capacity), &Origin::BuiltIn);
    let saved = model.save();
    assert!(saved.contains(r#""capacity": 3"#) && saved.contains(r#""start": "batch""#), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved, "canonical");

    // MU 1 starts in Pre, 2 and 3 in Bake, whose batch begins when MU 1 joins them at 5.
    let (occurrences, state) = run_for(&model.to_description(), 0, secs(100));
    let started: Vec<(u32, u64)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::WorkStarted { mu_id, at: 1, .. } => Some((mu_id, o.time.as_secs())),
            _ => None,
        })
        .collect();
    assert_eq!(started, [(2, 5), (3, 5), (1, 5)]);
    assert_eq!(state.objects[1].capacity, Capacity::Limited(3));
    assert_eq!(state.objects[2].statistics.mus_in, 3);
}

#[test]
fn a_stations_capacity_is_a_whole_number_from_1_and_holds_its_starting_mus() {
    let station = |attributes: Value| file(json!([{ "name": "S", "class": "Station", "attributes": attributes }]));
    assert!(load(&station(json!({ "capacity": 4, "starting_mus": 4, "start": "individual" }))).is_ok());
    assert_found(&station(json!({ "capacity": 0 })), "/instances/0/attributes/capacity", "at least 1");
    assert_found(&station(json!({ "capacity": "unlimited" })), "/instances/0/attributes/capacity", "only a Buffer can be unlimited");
    assert_found(&station(json!({ "capacity": -1 })), "/instances/0/attributes/capacity", "only a Buffer can be unlimited");
    assert_found(&station(json!({ "capacity": 10_001 })), "/instances/0/attributes/capacity", "at most 10,000");
    assert_found(&station(json!({ "capacity": 2, "starting_mus": 3 })), "/instances/0/attributes/starting_mus", "it starts with 3 MUs but holds only 2");
    assert_found(&station(json!({ "start": "all_at_once" })), "/instances/0/attributes/start", "use \"individual\" or \"batch\"");
    let buffer = file(json!([{ "name": "B", "class": "Buffer", "attributes": { "start": "batch" } }]));
    assert_found(&buffer, "/instances/0/attributes/start", "a Buffer has no attribute `start`");
}

// ---------- The second example ----------

fn buffered_line_file() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/buffered-line.json");
    std::fs::read_to_string(path).expect("models/buffered-line.json exists").replace("\r\n", "\n")
}

#[test]
fn the_buffered_line_file_builds_the_same_run_as_the_example_in_code() {
    let from_file = built(&buffered_line_file());
    let from_code = demo::buffered_line();
    for id in 0..from_code.object_count() {
        assert_eq!((from_file.kind(id), from_file.name(id), from_file.position(id)), (from_code.kind(id), from_code.name(id), from_code.position(id)));
    }
    for seed in [0, 7] {
        assert_eq!(run_for(&from_file, seed, secs(86_400)), run_for(&from_code, seed, secs(86_400)), "seed {seed}");
    }
}

#[test]
fn the_buffered_line_file_is_in_canonical_form_with_no_warnings() {
    let text = buffered_line_file();
    let model = load(&text).unwrap();
    assert_eq!(model.save(), text);
    assert!(model.warnings().is_empty(), "{:?}", model.warnings());
}

// ---------- Failure profiles ----------

fn mill_with(failures: Value) -> String {
    file(json!([
        { "name": "In", "class": "Source", "stream": 0, "successors": ["Mill"], "attributes": { "interval": "10" } },
        { "name": "Mill", "class": "Station", "stream": 9, "successors": ["Out"], "attributes": { "process_time": "5", "failures": failures } },
        { "name": "Out", "class": "Drain", "stream": 1 },
    ]))
}

fn profile(name: &str, availability: f64, stream: Option<u64>) -> Value {
    let mut fields = json!({ "name": name, "availability": availability, "repair_time": { "constant": "0:20" } });
    if let Some(stream) = stream {
        fields["stream"] = json!(stream);
    }
    fields
}

fn with_between(availability: Option<f64>, between: Value) -> Value {
    let mut fields = json!({ "name": "Jam", "repair_time": { "constant": "0:20" }, "time_between_failures": between });
    if let Some(availability) = availability {
        fields["availability"] = json!(availability);
    }
    fields
}

fn first_profile(text: &str) -> crabsim_model::Failures {
    load(text).unwrap().instances[1].attributes.failures.clone().unwrap().remove(0)
}

#[test]
fn a_profile_without_a_time_between_failures_has_none_and_saves_none() {
    let text = mill_with(json!([profile("Jam", 0.8, None)]));
    assert_eq!(first_profile(&text).time_between_failures, None);
    assert!(!load(&text).unwrap().save().contains("time_between_failures"));
}

#[test]
fn a_shape_for_the_time_between_failures_is_read_and_saved() {
    for (written, read) in [
        (json!("exponential"), TimeBetweenFailures::Exponential),
        (json!("constant"), TimeBetweenFailures::Constant),
        (json!({ "erlang": { "k": 3 } }), TimeBetweenFailures::Erlang { k: 3 }),
    ] {
        let text = mill_with(json!([with_between(Some(0.8), written.clone())]));
        let profile = first_profile(&text);
        assert_eq!((profile.availability, profile.time_between_failures.clone()), (Some(0.8), Some(read)));
        let saved = load(&text).unwrap().save();
        assert_eq!(serde_json::from_str::<Value>(&saved).unwrap()["instances"][1]["attributes"]["failures"][0]["time_between_failures"], written);
        assert_eq!(first_profile(&saved), profile);
    }
}

#[test]
fn a_time_between_failures_given_whole_takes_the_place_of_the_availability() {
    let text = mill_with(json!([with_between(None, json!({ "constant": "0:20" }))]));
    let profile = first_profile(&text);
    assert_eq!(profile.availability, None);
    assert_eq!(profile.time_between_failures, Some(TimeBetweenFailures::Given(TimeDistribution::Constant(secs(20)))));
    assert_eq!(profile.availability_share(), 0.5);
    let saved = load(&text).unwrap().save();
    assert!(!saved.contains("availability"), "{saved}");
    assert_eq!(first_profile(&saved), profile);
    // 20 s up and 20 s repairs: the run's profile is half available, and fails every 40 s.
    let description = built(&text);
    let mut run = description.build(3);
    run.init().unwrap();
    run.advance_to(secs(400)).unwrap();
    let mill = run.state().objects.into_iter().find(|object| description.name(object.id) == Some("Mill")).unwrap();
    assert_eq!(mill.failure_profiles[0].availability, 0.5);
    assert_eq!(mill.failure_profiles[0].failures, 10);
}

#[test]
fn every_distribution_can_be_given_whole_and_an_exponential_is_one() {
    for given in [
        json!({ "exponential": { "mean": "00:01:00" } }),
        json!({ "erlang": { "mean": "00:01:00", "k": 2 } }),
        json!({ "uniform": { "min": "00:00:30", "max": "00:01:30" } }),
        json!({ "normal": { "mean": "00:01:00", "std": "00:00:10" } }),
    ] {
        let text = mill_with(json!([with_between(None, given.clone())]));
        let profile = first_profile(&text);
        assert!(matches!(profile.time_between_failures, Some(TimeBetweenFailures::Given(_))), "{given}");
        assert_eq!(profile.availability_share(), 0.75, "{given}");
        let saved = load(&text).unwrap().save();
        assert_eq!(serde_json::from_str::<Value>(&saved).unwrap()["instances"][1]["attributes"]["failures"][0]["time_between_failures"], given);
    }
}

#[test]
fn a_repair_time_can_be_exponential() {
    let text = mill_with(json!([{ "name": "Jam", "availability": 0.8, "repair_time": { "exponential": { "mean": "0:20" } } }]));
    assert_eq!(first_profile(&text).repair_time, TimeDistribution::Exponential(secs(20)));
    assert_eq!(first_profile(&load(&text).unwrap().save()).repair_time, TimeDistribution::Exponential(secs(20)));
    assert_found(&mill_with(json!([{ "name": "Jam", "availability": 0.8, "repair_time": { "exponential": { "mean": "0" } } }])), "/instances/1/attributes/failures/0/repair_time/exponential/mean", "has to take some time");
}

#[test]
fn the_availability_and_a_whole_time_between_failures_go_one_without_the_other() {
    let at = "/instances/1/attributes/failures/0";
    assert_found(&mill_with(json!([with_between(Some(0.8), json!({ "constant": "0:20" }))])), at, "not both");
    assert_found(&mill_with(json!([with_between(None, json!("exponential"))])), at, "`availability` is missing");
    assert_found(&mill_with(json!([{ "name": "Jam", "repair_time": { "constant": "0:20" } }])), at, "`availability` is missing");
}

#[test]
fn a_time_between_failures_is_checked() {
    let at = "/instances/1/attributes/failures/0/time_between_failures";
    assert_found(&mill_with(json!([with_between(Some(0.8), json!("weibull"))])), at, "not a time between failures");
    assert_found(&mill_with(json!([with_between(Some(0.8), json!({ "erlang": { "k": 0 } }))])), &format!("{at}/erlang/k"), "at least 1");
    assert_found(&mill_with(json!([with_between(None, json!({ "constant": "0" }))])), &format!("{at}/constant"), "above 0");
    assert_found(&mill_with(json!([with_between(None, json!({ "uniform": { "min": "2:00", "max": "1:00" } }))])), &format!("{at}/uniform"), "`min` can't be more than `max`");
}

#[test]
fn a_single_failures_object_reads_as_a_list_of_one_named_failures_and_saves_as_a_list() {
    let text = mill_with(json!({ "availability": 0.8, "repair_time": { "constant": "0:20" } }));
    let model = load(&text).unwrap();
    let list = model.instances[1].attributes.failures.clone().unwrap();
    assert_eq!((list.len(), list[0].name.as_str(), list[0].stream), (1, "Failures", None));
    let saved = model.save();
    assert!(saved.contains("\"name\": \"Failures\""), "{saved}");
    assert_eq!(load(&saved).unwrap().instances[1].attributes.failures, Some(list));
}

#[test]
fn a_single_profile_from_an_older_file_fails_exactly_as_the_same_profile_named_in_a_list() {
    let old = built(&mill_with(json!({ "availability": 0.8, "repair_time": { "constant": "0:20" } })));
    let new = built(&mill_with(json!([profile("Failures", 0.8, None)])));
    assert_eq!(run_for(&old, 3, secs(86_400)), run_for(&new, 3, secs(86_400)));
}

#[test]
fn profiles_are_named_uniquely_and_checked_one_by_one() {
    assert_found(&mill_with(json!([profile("Jam", 0.9, None), profile("Jam", 0.9, None)])), "/instances/1/attributes/failures/1/name", "already a failure profile named \"Jam\"");
    assert_found(&mill_with(json!([profile("Jam", 0.9, None), profile("Wear", 1.0, None)])), "/instances/1/attributes/failures/1/availability", "above 0 and below 1");
    assert_found(&mill_with(json!([profile("", 0.9, None)])), "/instances/1/attributes/failures/0/name", "can't be empty");
    assert_found(&mill_with(json!([{ "availability": 0.9, "repair_time": { "constant": "0:20" } }])), "/instances/1/attributes/failures/0", "needs a `name`");
    assert_found(&mill_with(json!([{ "name": "A", "stream": -1, "availability": 0.9, "repair_time": { "constant": "0:20" } }])), "/instances/1/attributes/failures/0/stream", "whole number");
}

#[test]
fn two_profiles_reach_the_run_each_failing_on_its_own_and_adding_one_leaves_the_other_alone() {
    let wear = profile("Tool wear", 0.9, Some(21));
    let jam = profile("Jam", 0.8, Some(22));
    let failures_of = |list: Value| {
        let description = built(&mill_with(list));
        let mut run = description.build(3);
        run.init().unwrap();
        run.advance_to(secs(86_400)).unwrap();
        let state = run.state();
        state.objects.into_iter().find(|object| description.name(object.id) == Some("Mill")).unwrap().failure_profiles
    };
    let alone = failures_of(json!([wear.clone()]));
    let both = failures_of(json!([wear, jam]));
    assert_eq!(both.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Tool wear", "Jam"]);
    assert!(both[1].failures > 10, "{both:?}");
    assert_eq!(alone[0].failures, both[0].failures, "its own stream, so another profile doesn't change when it fails");
}

#[test]
fn a_class_hands_its_whole_list_to_its_instances() {
    let text = json!({ "format_version": 2,
        "classes": [{ "name": "Lathe", "parent": "Station", "attributes": { "failures": [profile("Wear", 0.9, Some(5)), profile("Jam", 0.8, Some(6))] } }],
        "instances": [{ "name": "L1", "class": "Lathe", "stream": 0 }], "connections": [] })
    .to_string();
    let model = load(&text).unwrap();
    let resolved = model.resolve(0).unwrap();
    assert_eq!(resolved.attributes.failures.map(|list| list.len()), Some(2));
}

#[test]
fn two_profiles_of_one_object_cant_share_a_stream_counting_a_place_as_one() {
    assert_found(&mill_with(json!([profile("Wear", 0.9, Some(4)), profile("Jam", 0.9, Some(4))])), "/instances/1/attributes/failures/1/stream", "\"Wear\" already has stream 4");
    assert_found(&mill_with(json!([profile("Wear", 0.9, Some(1)), profile("Jam", 0.9, None)])), "/instances/1/attributes/failures/1/stream", "already has stream 1");
}

#[test]
fn a_classs_profiles_fail_apart_in_each_instance() {
    let text = json!({ "format_version": 2,
        "classes": [{ "name": "Lathe", "parent": "Station", "attributes": { "process_time": "5", "failures": [{ "name": "Jam", "stream": 3, "availability": 0.8, "repair_time": { "erlang": { "mean": "0:20", "k": 2 } } }] } }],
        "instances": [
            { "name": "In", "class": "Source", "stream": 0, "attributes": { "interval": "1" } },
            { "name": "L1", "class": "Lathe", "stream": 1 }, { "name": "L2", "class": "Lathe", "stream": 2 },
            { "name": "Out", "class": "Drain", "stream": 3 }],
        "connections": [
            { "from": "In", "to": "L1", "exit": 1, "entrance": 1 }, { "from": "In", "to": "L2", "exit": 2, "entrance": 1 },
            { "from": "L1", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "L2", "to": "Out", "exit": 1, "entrance": 2 }] })
    .to_string();
    let description = built(&text);
    let (_, state) = run_for(&description, 5, secs(86_400));
    let jam = |name: &str| state.objects.iter().find(|object| description.name(object.id) == Some(name)).unwrap().failure_profiles[0].clone();
    assert_ne!(jam("L1").time_failed, jam("L2").time_failed, "each instance's own stream");
}

// ---------- Time bases ----------

#[test]
fn a_profiles_time_basis_is_read_saved_only_when_not_simulation_and_reaches_the_run() {
    let mut wear = profile("Wear", 0.9, Some(0));
    wear["time_basis"] = json!("processing");
    let jam = profile("Jam", 0.9, Some(1));
    let model = load(&mill_with(json!([wear, jam]))).unwrap();
    let list = model.instances[1].attributes.failures.clone().unwrap();
    assert_eq!((list[0].time_basis, list[1].time_basis), (crabsim_model::TimeBasis::Processing, crabsim_model::TimeBasis::Simulation));
    let saved = model.save();
    assert_eq!(saved.matches("\"time_basis\"").count(), 1, "simulation time is the default, left out: {saved}");
    let (_, state) = run_for(&model.to_description(), 3, secs(86_400));
    let mill = state.objects.iter().find(|object| object.failure_profiles.len() == 2).unwrap();
    assert_eq!(mill.failure_profiles[0].time_basis, crabsim::TimeBasis::Processing);
}

#[test]
fn a_time_basis_is_one_of_three_and_a_buffer_or_drain_has_no_processing_time() {
    let mut odd = profile("Wear", 0.9, None);
    odd["time_basis"] = json!("calendar");
    assert_found(&mill_with(json!([odd])), "/instances/1/attributes/failures/0/time_basis", "is not a time basis");
    let mut processing = profile("Full", 0.9, None);
    processing["time_basis"] = json!("processing");
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": { "failures": [processing.clone()] } },
        { "name": "Out", "class": "Drain", "attributes": { "failures": [processing.clone()] } },
    ]));
    let found = found(&text);
    assert!(found.iter().any(|problem| problem.starts_with("/instances/1/attributes/failures/0/time_basis: a Drain is never busy")), "{found:#?}");
    assert!(!found.iter().any(|problem| problem.starts_with("/instances/0/")), "a Source has processing time: {found:#?}");
    let mut working = profile("Full", 0.9, None);
    working["time_basis"] = json!("working");
    assert!(load(&file(json!([{ "name": "B", "class": "Buffer", "attributes": { "failures": [working] } }]))).is_ok());
}

// ---------- MU classes (ADR 0021) ----------

/// A Source called In with these attributes and an interval of 10 s, feeding a Drain called Out.
fn line_making(mut source_attributes: Value) -> Value {
    source_attributes["interval"] = json!("10");
    json!([
        { "name": "In", "class": "Source", "successors": ["Out"], "attributes": source_attributes },
        { "name": "Out", "class": "Drain" },
    ])
}

#[test]
fn an_mu_class_derives_from_the_built_in_mu_and_inherits_what_it_doesnt_set() {
    let text = with_classes(json!([{ "name": "Tote", "parent": "MU", "attributes": { "length": 0.8 } }]), line_making(json!({})));
    let model = load(&text).unwrap();

    let tote = model.resolve_class("Tote").unwrap();
    assert_eq!(tote.built_in, "MU");
    assert_eq!((tote.attributes.length, tote.origin(Attribute::Length)), (Some(0.8), &Origin::Class("Tote".into())));
    assert_eq!((tote.attributes.width, tote.origin(Attribute::Width)), (Some(0.4), &Origin::BuiltIn));
    assert_eq!((tote.attributes.booking_point, tote.origin(Attribute::BookingPoint)), (Some(0.5), &Origin::BuiltIn));
    assert_eq!(model.mu_classes(), vec!["MU", "Tote"]);
}

#[test]
fn a_source_makes_built_in_mus_unless_given_an_mu_class() {
    let model = load(&file(line_making(json!({})))).unwrap();

    let resolved = model.resolve(0).unwrap();
    assert_eq!((resolved.attributes.mu_class.as_deref(), resolved.origin(Attribute::MuClass)), (Some("MU"), &Origin::BuiltIn));
    let description = model.to_description();
    assert_eq!(description.mu_kinds(), &[crabsim::MuKind::default()]);
    assert_eq!(description.mu_kind(0), 0);
}

#[test]
fn a_source_makes_mus_of_its_mu_class_with_its_own_values() {
    let text = with_classes(
        json!([{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }]),
        json!([
            { "name": "Pallets", "class": "Source", "successors": ["Out"], "attributes": { "interval": "10", "mu_class": "Pallet" } },
            { "name": "Long pallets", "class": "Source", "successors": ["Out"], "attributes": { "interval": "10", "mu_class": "Pallet", "mu_values": { "length": 1.6, "booking_point": 0 } } },
            { "name": "Also pallets", "class": "Source", "successors": ["Out"], "attributes": { "interval": "10", "mu_class": "Pallet" } },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    let description = load(&text).unwrap().to_description();

    let kind = |source: u32| description.mu_kinds()[usize::from(description.mu_kind(source))];
    assert_eq!(kind(0), crabsim::MuKind { length: 1.2, width: 0.8, booking_point: 0.5 });
    assert_eq!(kind(1), crabsim::MuKind { length: 1.6, width: 0.8, booking_point: 0.0 });
    assert_eq!(description.mu_kind(2), description.mu_kind(0), "the same values are one kind");
    assert_eq!(description.mu_kinds().len(), 3, "the built-in MU's, and two");
}

#[test]
fn a_models_own_values_for_the_built_in_mu_are_every_default_mus() {
    let text = with_classes(json!([{ "name": "MU", "attributes": { "width": 0.5 } }]), line_making(json!({})));
    let model = load(&text).unwrap();

    assert!(model.class("MU").unwrap().refines_built_in());
    let description = model.to_description();
    assert_eq!(description.mu_kinds()[0], crabsim::MuKind { length: 0.6, width: 0.5, booking_point: 0.5 });
    assert_eq!(description.mu_kind(0), 0);
}

#[test]
fn mu_classes_and_a_sources_mu_values_survive_saving() {
    let text = with_classes(
        json!([{ "name": "Tote", "parent": "MU", "attributes": { "length": 0.6, "width": 0.4, "booking_point": 0.25, "description": "A grey tote" } }]),
        line_making(json!({ "mu_class": "Tote", "mu_values": { "width": 0.45 } })),
    );
    let model = load(&text).unwrap();
    let saved = model.save();

    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved);
    let written: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(written["instances"][0]["attributes"]["mu_values"], json!({ "width": 0.45 }), "only what it sets: {saved}");
}

#[test]
fn an_mu_class_cant_be_placed_as_an_instance() {
    let text = with_classes(
        json!([{ "name": "Tote", "parent": "MU" }]),
        json!([{ "name": "A tote", "class": "Tote" }, { "name": "An MU", "class": "MU" }]),
    );
    assert_found(&text, "/instances/0/class", "`Tote` is an MU class");
    assert_found(&text, "/instances/1/class", "`MU` is an MU class");
}

#[test]
fn a_sources_mu_class_must_be_an_mu_class() {
    let unknown = with_classes(json!([{ "name": "Tote", "parent": "MU" }]), line_making(json!({ "mu_class": "Tot" })));
    assert_found(&unknown, "/instances/0/attributes/mu_class", "no MU class is called `Tot` (did you mean `Tote`?)");
    let object_class = file(line_making(json!({ "mu_class": "Station" })));
    assert_found(&object_class, "/instances/0/attributes/mu_class", "`Station` is not an MU class");
    let on_a_class = with_classes(json!([{ "name": "Feeder", "parent": "Source", "attributes": { "mu_class": "Nothing" } }]), line_making(json!({})));
    assert_found(&on_a_class, "/classes/0/attributes/mu_class", "no MU class is called `Nothing`");
}

#[test]
fn an_mu_class_has_only_an_mus_attributes_and_a_source_alone_has_an_mu_class() {
    let text = with_classes(
        json!([{ "name": "Tote", "parent": "MU", "attributes": { "process_time": "10" } }]),
        json!([
            { "name": "In", "class": "Source", "successors": ["Mill"] },
            { "name": "Mill", "class": "Station", "successors": ["Out"], "attributes": { "mu_class": "Tote", "length": 2.0 } },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    assert_found(&text, "/classes/0/attributes/process_time", "an MU has no attribute `process_time`");
    assert_found(&text, "/instances/1/attributes/mu_class", "a Station has no attribute `mu_class`");
    assert_found(&text, "/instances/1/attributes/length", "a Station has no attribute `length`");
}

#[test]
fn an_mus_footprint_is_above_0_and_its_booking_point_on_it() {
    let text = with_classes(
        json!([{ "name": "Odd", "parent": "MU", "attributes": { "length": 0, "width": -1, "booking_point": 1.5 } }]),
        line_making(json!({ "mu_class": "Odd", "mu_values": { "booking_point": -0.1, "length": "long" } })),
    );
    assert_found(&text, "/classes/0/attributes/length", "a length must be above 0");
    assert_found(&text, "/classes/0/attributes/width", "a width must be above 0");
    assert_found(&text, "/classes/0/attributes/booking_point", "from 0 (its front) to 1 (its rear)");
    assert_found(&text, "/instances/0/attributes/mu_values/booking_point", "from 0 (its front) to 1 (its rear)");
    assert_found(&text, "/instances/0/attributes/mu_values/length", "should be a number");
    let unknown = file(line_making(json!({ "mu_values": { "height": 1.0 } })));
    assert_found(&unknown, "/instances/0/attributes/mu_values/height", "MU class `MU` has no attribute `height`");
}

// ---------- Conveyors (spec issue 133, PR 2) ----------

/// In -> Belt -> Out, the Belt with these attributes.
fn belt_line(belt: Value) -> String {
    file(json!([
        { "name": "In", "class": "Source", "successors": ["Belt"], "attributes": { "interval": "10" } },
        { "name": "Belt", "class": "Conveyor", "successors": ["Out"], "attributes": belt },
        { "name": "Out", "class": "Drain" },
    ]))
}

#[test]
fn a_conveyor_has_a_path_width_speed_and_gap_and_its_size_is_theirs() {
    let model = load(&belt_line(json!({ "path": [{ "straight": 10 }], "speed": 0.5, "gap": 0.1, "dimensions": { "length": 1, "width": 1, "height": 0.8, "rotation_degrees": 90 } }))).unwrap();

    let belt = model.resolve(1).unwrap();
    assert_eq!(belt.built_in, "Conveyor");
    assert_eq!(belt.attributes.path, Some(vec![crabsim_model::Segment::straight(10.0)]));
    assert_eq!((belt.attributes.width, belt.attributes.speed, belt.attributes.gap), (Some(0.6), Some(0.5), Some(0.1)));
    let size = belt.attributes.dimensions.unwrap();
    assert_eq!((size.length, size.width, size.height, size.rotation_degrees), (10.0, 0.6, 0.8, 90.0), "its length and width are its own");
    let description = model.to_description();
    assert_eq!(description.kind(1), crabsim::ObjectKind::Conveyor);
    // A view draws it along its path, so its size there is its bounds, unturned: 0.6 m across
    // and 10 m up the y axis.
    let drawn = description.dimensions(1);
    assert!((drawn.length - 0.6).abs() < 1e-9 && (drawn.width - 10.0).abs() < 1e-9 && drawn.rotation_degrees == 0.0, "{drawn:?}");
}

#[test]
fn a_conveyor_by_default_is_5_m_long_0_6_m_wide_at_0_5_m_a_second() {
    let model = load(&belt_line(json!({}))).unwrap();
    let belt = model.resolve(1).unwrap().attributes;
    assert_eq!((crabsim_model::path_length(&belt.path.unwrap()), belt.width, belt.speed, belt.gap), (5.0, Some(0.6), Some(0.5), Some(0.0)));
}

#[test]
fn a_conveyor_file_runs_as_the_conveyor_built_in_code() {
    let text = belt_line(json!({ "path": [{ "straight": 10 }] }));
    let (occurrences, _) = run_for(&load(&text).unwrap().to_description(), 0, secs(55));
    let left: Vec<f64> = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::MuLeft { .. })).map(|o| o.time.as_secs_f64()).collect();
    assert_eq!(left, [30.0, 40.0, 50.0]);
}

#[test]
fn a_conveyors_path_and_values_survive_saving() {
    let model = load(&belt_line(json!({ "path": [{ "straight": 4 }, { "straight": 2.5 }], "width": 0.8, "speed": 1.25, "gap": 0.05 }))).unwrap();
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    let written: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(written["instances"][1]["attributes"]["path"], json!([{ "straight": 4.0 }, { "straight": 2.5 }]));
}

#[test]
fn a_conveyors_values_are_checked() {
    assert_found(&belt_line(json!({ "path": [{ "straigt": 3 }] })), "/instances/1/attributes/path/0/straigt", "did you mean `straight`?");
    assert_found(&belt_line(json!({ "path": [{ "straight": 0 }] })), "/instances/1/attributes/path/0/straight", "above 0");
    assert_found(&belt_line(json!({ "path": [] })), "/instances/1/attributes/path", "at least one segment");
    assert_found(&belt_line(json!({ "path": 10 })), "/instances/1/attributes/path", "a list of segments");
    assert_found(&belt_line(json!({ "speed": 0 })), "/instances/1/attributes/speed", "above 0");
    assert_found(&belt_line(json!({ "gap": -0.1 })), "/instances/1/attributes/gap", "0 or more");
    assert_found(&belt_line(json!({ "width": 0 })), "/instances/1/attributes/width", "above 0");
    assert_found(&belt_line(json!({ "process_time": "10" })), "/instances/1/attributes/process_time", "a Conveyor has no attribute");
}

// ---------- Paths (spec issue 141, PR 1) ----------

#[test]
fn every_kind_of_segment_reads_and_saves_as_written() {
    let path = json!([
        { "straight": 4.0 },
        { "straight": { "length": 2.0, "rise": 0.5 } },
        { "transition": { "length": 1.0, "to_radius": 2.0 } },
        { "arc": { "radius": 2.0, "angle": 90.0 } },
        { "transition": { "length": 1.0, "to_radius": "straight" } },
        { "arc": { "radius": 3.0, "angle": -45.0, "rise": -0.25 } },
        { "helix": { "radius": 1.5, "turns": 2.0, "rise": 3.0 } },
    ]);
    let model = load(&belt_line(json!({ "path": path, "direction": "backward", "min_radius": 1.0, "max_incline": 20.0 }))).unwrap();
    let belt = model.resolve(1).unwrap().attributes;
    use crabsim_model::{Bend, Direction, Segment};
    assert_eq!(
        belt.path.as_deref().unwrap(),
        [
            Segment::straight(4.0),
            Segment::Straight { length: 2.0, rise: 0.5 },
            Segment::Transition { length: 1.0, to: Bend::Radius(2.0), rise: 0.0 },
            Segment::Arc { radius: 2.0, angle: 90.0, rise: 0.0 },
            Segment::Transition { length: 1.0, to: Bend::Straight, rise: 0.0 },
            Segment::Arc { radius: 3.0, angle: -45.0, rise: -0.25 },
            Segment::Helix { radius: 1.5, turns: 2.0, rise: 3.0 },
        ]
    );
    assert_eq!((belt.direction, belt.min_radius, belt.max_incline), (Some(Direction::Backward), Some(1.0), Some(20.0)));
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    let written: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(written["instances"][1]["attributes"]["path"], path);
    assert_eq!(written["instances"][1]["attributes"]["direction"], json!("backward"));
}

#[test]
fn a_conveyor_runs_forward_with_no_bend_limit_and_30_degrees_of_incline_unless_set() {
    let belt = load(&belt_line(json!({}))).unwrap().resolve(1).unwrap().attributes;
    assert_eq!((belt.direction, belt.min_radius, belt.max_incline), (Some(crabsim_model::Direction::Forward), None, Some(30.0)));
}

#[test]
fn a_rising_path_takes_its_length_in_3d_to_cross() {
    // 6 m in plan rising 8 m is 10 m along it, which at 0.5 m/s is the 20 s a flat 10 m takes.
    let text = belt_line(json!({ "path": [{ "straight": { "length": 6, "rise": 8 } }], "max_incline": 60 }));
    let model = load(&text).unwrap();
    assert_eq!(crabsim_model::path_length(model.resolve(1).unwrap().attributes.path.as_deref().unwrap()), 10.0);
    let (occurrences, _) = run_for(&model.to_description(), 0, secs(55));
    let left: Vec<f64> = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::MuLeft { .. })).map(|o| o.time.as_secs_f64()).collect();
    assert_eq!(left, [30.0, 40.0, 50.0]);
}

#[test]
fn a_curved_path_is_as_long_as_its_segments_in_3d() {
    let model = load(&belt_line(json!({ "path": [{ "straight": 2 }, { "arc": { "radius": 2, "angle": 90 } }, { "helix": { "radius": 1.5, "turns": 1, "rise": 2 } }] }))).unwrap();
    let plan_helix = 1.5 * std::f64::consts::TAU;
    let expected = 2.0 + std::f64::consts::PI + (plan_helix * plan_helix + 4.0).sqrt();
    assert!((crabsim_model::path_length(model.resolve(1).unwrap().attributes.path.as_deref().unwrap()) - expected).abs() < 1e-12);
}

#[test]
fn each_segments_own_values_are_checked_where_they_are() {
    let segment = |segment: Value| belt_line(json!({ "path": [{ "straight": 1 }, segment] }));
    assert_found(&segment(json!({ "arc": { "radius": 0, "angle": 90 } })), "/instances/1/attributes/path/1/arc/radius", "above 0");
    assert_found(&segment(json!({ "arc": { "radius": 2, "angle": 0 } })), "/instances/1/attributes/path/1/arc/angle", "not 0");
    assert_found(&segment(json!({ "arc": { "radius": 2, "angle": 400 } })), "/instances/1/attributes/path/1/arc/angle", "a helix");
    assert_found(&segment(json!({ "arc": { "radius": 2 } })), "/instances/1/attributes/path/1/arc", "`angle` is missing");
    assert_found(&segment(json!({ "arc": { "radious": 2, "angle": 90 } })), "/instances/1/attributes/path/1/arc/radious", "did you mean `radius`?");
    assert_found(&segment(json!({ "straight": { "length": 2, "rise": "up" } })), "/instances/1/attributes/path/1/straight/rise", "should be a number");
    assert_found(&segment(json!({ "straight": { "length": -2, "rise": 1 } })), "/instances/1/attributes/path/1/straight/length", "above 0");
    assert_found(&segment(json!({ "transition": { "length": 1 } })), "/instances/1/attributes/path/1/transition", "`to_radius` is missing");
    assert_found(&segment(json!({ "transition": { "length": 1, "to_radius": "round" } })), "/instances/1/attributes/path/1/transition/to_radius", "or \"straight\"");
    assert_found(&segment(json!({ "transition": { "length": 1, "to_radius": 0 } })), "/instances/1/attributes/path/1/transition/to_radius", "not 0");
    assert_found(&segment(json!({ "transition": { "length": 1, "to_radius": "straight" } })), "/instances/1/attributes/path/1/transition", "eases nothing");
    assert_found(&segment(json!({ "helix": { "radius": 2, "turns": 1 } })), "/instances/1/attributes/path/1/helix", "`rise` is missing");
    assert_found(&segment(json!({ "helix": { "radius": 2, "turns": 1, "rise": 0 } })), "/instances/1/attributes/path/1/helix/rise", "a flat turn is an arc");
    assert_found(&segment(json!({ "helix": { "radius": 2, "turns": 0, "rise": 1 } })), "/instances/1/attributes/path/1/helix/turns", "not 0");
    assert_found(&segment(json!({ "spiral": 2 })), "/instances/1/attributes/path/1/spiral", "unknown segment `spiral`");
    assert_found(&belt_line(json!({ "direction": "left" })), "/instances/1/attributes/direction", "\"forward\" or \"backward\"");
    assert_found(&belt_line(json!({ "min_radius": 0 })), "/instances/1/attributes/min_radius", "above 0");
    assert_found(&belt_line(json!({ "max_incline": 90 })), "/instances/1/attributes/max_incline", "below 90");
    // A transition eases from the bend the arc before it ends with.
    let eases = belt_line(json!({ "path": [{ "arc": { "radius": 2, "angle": 30 } }, { "transition": { "length": 1, "to_radius": 2 } }] }));
    assert_found(&eases, "/instances/1/attributes/path/1/transition", "eases nothing");
}

#[test]
fn a_path_must_keep_within_its_conveyors_width_and_limits() {
    let arc = |radius: f64| json!([{ "arc": { "radius": radius, "angle": 90 } }]);
    // Half its width of 0.6 m is 0.3 m.
    assert_found(&belt_line(json!({ "path": arc(0.3) })), "/instances/1/attributes/path/0", "its inner edge would fold");
    assert!(load(&belt_line(json!({ "path": arc(0.31) }))).is_ok());
    assert_found(&belt_line(json!({ "path": arc(0.8), "min_radius": 1 })), "/instances/1/attributes/path/0", "tighter than its min_radius of 1 m");
    // 30° by default: a rise of 1 m over 1.5 m is 33.7°.
    let steep = json!([{ "straight": 1 }, { "straight": { "length": 1.5, "rise": -1 } }]);
    assert_found(&belt_line(json!({ "path": steep })), "/instances/1/attributes/path/1", "falls at 33.7°, steeper than its max_incline of 30°");
    assert!(load(&belt_line(json!({ "path": steep, "max_incline": 35 }))).is_ok());
    let helix = json!([{ "helix": { "radius": 0.5, "turns": 1, "rise": 3 } }]);
    assert_found(&belt_line(json!({ "path": helix })), "/instances/1/attributes/path/0", "climbs at 43.7°");
    // A transition's tightest bend is where it is most curved.
    let into = json!([{ "transition": { "length": 1, "to_radius": -0.25 } }]);
    assert_found(&belt_line(json!({ "path": into })), "/instances/1/attributes/path/0", "radius of 0.25 m");
}

#[test]
fn a_path_inherited_from_a_class_is_checked_against_the_instances_own_width() {
    let text = with_classes(
        json!([{ "name": "Curve", "parent": "Conveyor", "attributes": { "path": [{ "arc": { "radius": 0.5, "angle": 90 } }] } }]),
        json!([
            { "name": "In", "class": "Source", "successors": ["Belt"], "attributes": { "interval": "10" } },
            { "name": "Belt", "class": "Curve", "successors": ["Out"], "attributes": { "width": 1.2 } },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    assert_found(&text, "/instances/1/attributes/width", "no more than half its width of 1.2 m");
    let no_instance_values = text.replace(r#""attributes":{"width":1.2}"#, r#""attributes":{"min_radius":0.6}"#);
    assert_found(&no_instance_values, "/instances/1/attributes/min_radius", "tighter than its min_radius of 0.6 m");
}

#[test]
fn a_conveyor_is_placed_by_where_its_path_starts_and_drawn_from_there() {
    // At (1, 2), heading up the y axis: a view draws its 10 m straight centred 5 m on.
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["Belt"], "position": { "x": 0, "y": 0 } },
        { "name": "Belt", "class": "Conveyor", "successors": ["Out"], "position": { "x": 1, "y": 2 },
          "attributes": { "path": [{ "straight": 10 }], "dimensions": { "length": 1, "width": 1, "height": 0.8, "rotation_degrees": 90 } } },
        { "name": "Out", "class": "Drain", "position": { "x": 1, "y": 14 } },
    ]));
    let model = load(&text).unwrap();
    let description = model.to_description();
    let centre = description.position(1).unwrap();
    assert!((centre.x - 1.0).abs() < 1e-12 && (centre.y - 7.0).abs() < 1e-12, "{centre:?}");
    assert_eq!(description.position(2).unwrap().y, 14.0, "anything else is drawn where it is placed");
    let back = model.position_drawn_at(1, centre);
    assert!((back.x - 1.0).abs() < 1e-12 && (back.y - 2.0).abs() < 1e-12, "{back:?}");
    // Its drawing is relative to that centre, from where its MUs enter: backward, the far end.
    let drawing = model.drawing(1).unwrap();
    let (along, first) = drawing.points[0];
    assert!(along == 0.0 && first.x.abs() < 1e-9 && (first.y + 5.0).abs() < 1e-9, "{first:?}");
    let backward = load(&text.replace(r#""path":[{"straight":10}]"#, r#""direction":"backward","path":[{"straight":10}]"#)).unwrap();
    assert_eq!(backward.to_description().position(1), description.position(1));
    let first = backward.drawing(1).unwrap().points[0].1;
    assert!((first.y - 5.0).abs() < 1e-9 && (first.heading_degrees + 90.0).abs() < 1e-9, "{first:?}");
    assert!(model.drawing(0).is_none(), "a Source has no path");
}

#[test]
fn a_curved_conveyor_is_drawn_from_the_centre_of_its_bounds() {
    // From (0, 0) heading along x: 4 m on, then a quarter circle of radius 2 to the left, which
    // ends at (6, 2). With its 0.6 m width, its bounds run from (0, -0.3) to (6.3, 2).
    let text = file(json!([
        { "name": "Belt", "class": "Conveyor", "position": { "x": 0, "y": 0 }, "attributes": { "path": [{ "straight": 4 }, { "arc": { "radius": 2, "angle": 90 } }] } },
    ]));
    let model = load(&text).unwrap();
    let centre = model.to_description().position(0).unwrap();
    assert!((centre.x - 3.15).abs() < 1e-6 && (centre.y - 0.85).abs() < 1e-6, "{centre:?}");
    let size = model.to_description().dimensions(0);
    assert!((size.length - 6.3).abs() < 1e-6 && (size.width - 2.3).abs() < 1e-6, "{size:?}");
    let back = model.position_drawn_at(0, centre);
    assert!(back.x.abs() < 1e-9 && back.y.abs() < 1e-9, "{back:?}");
    let end = model.drawing(0).unwrap().points.last().unwrap().1;
    assert!((end.x - 2.85).abs() < 1e-6 && (end.y - 1.15).abs() < 1e-6 && (end.heading_degrees - 90.0).abs() < 1e-6, "{end:?}");
}

#[test]
fn an_mu_sticking_out_in_a_conveyors_tightest_bend_is_a_warning() {
    let line = |length: f64| {
        with_classes(
            json!([{ "name": "Crate", "parent": "MU", "attributes": { "length": length, "width": 0.4 } }]),
            json!([
                { "name": "In", "class": "Source", "successors": ["Straight"], "attributes": { "interval": "10", "mu_class": "Crate" } },
                { "name": "Straight", "class": "Conveyor", "successors": ["Curve"] },
                { "name": "Curve", "class": "Conveyor", "successors": ["Out"], "attributes": { "path": [{ "arc": { "radius": 1, "angle": 90 } }] } },
                { "name": "Out", "class": "Drain" },
            ]),
        )
    };
    // 1.2 by 0.4 on a radius of 1: its outer corners are sqrt(1.2² + 0.6²) - 1 = 0.34 m out, past
    // the 0.3 m to the edge. Reached through a straight conveyor it fits.
    let warnings = load(&line(1.2)).unwrap().warnings();
    assert!(warnings.iter().any(|w| w.pointer == "/instances/0" && w.message.contains("conveyor `Curve`'s tightest bend, of radius 1 m, their corners stick out 0.04 m")), "{warnings:#?}");
    assert!(load(&line(0.6)).unwrap().warnings().is_empty());
}


#[test]
fn a_conveyor_can_lead_into_a_conveyor() {
    let text = file(json!([
        { "name": "In", "class": "Source", "successors": ["A"], "attributes": { "interval": "10" } },
        { "name": "A", "class": "Conveyor", "successors": ["B"], "attributes": { "speed": 1.0 } },
        { "name": "B", "class": "Conveyor", "successors": ["Out"] },
        { "name": "Out", "class": "Drain" },
    ]));
    let model = load(&text).unwrap();
    assert_eq!(model.resolve(1).unwrap().attributes.speed, Some(1.0));
    // And it runs: an MU every 10 s, 10 s then 20 s on the conveyors.
    let mut run = model.to_description().build(0);
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(100)).unwrap();
    assert!(run.state().objects[3].statistics.mus_in > 0);
}

#[test]
fn a_conveyor_accumulates_unless_the_file_says_it_doesnt() {
    let belt = |attributes: serde_json::Value| {
        file(json!([
            { "name": "In", "class": "Source", "successors": ["Belt"], "attributes": { "interval": "10" } },
            { "name": "Belt", "class": "Conveyor", "successors": ["Out"], "attributes": attributes },
            { "name": "Out", "class": "Drain" },
        ]))
    };
    let model = load(&belt(json!({}))).unwrap();
    assert_eq!(model.resolve(1).unwrap().attributes.accumulating, Some(true));
    let model = load(&belt(json!({ "accumulating": false }))).unwrap();
    assert_eq!(model.resolve(1).unwrap().attributes.accumulating, Some(false));
    let saved = model.save();
    assert!(saved.contains(r#""accumulating": false"#), "{saved}");
    assert_found(&belt(json!({ "accumulating": "no" })), "/instances/1/attributes/accumulating", "true or false");
    let station = file(json!([{ "name": "S", "class": "Station", "attributes": { "accumulating": true } }]));
    assert_found(&station, "/instances/0/attributes/accumulating", "a Station has no attribute");
}

#[test]
fn an_mu_class_too_big_for_a_conveyor_its_source_reaches_is_a_warning() {
    let text = with_classes(
        json!([{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }]),
        json!([
            { "name": "In", "class": "Source", "successors": ["Mill"], "attributes": { "interval": "10", "mu_class": "Pallet" } },
            { "name": "Mill", "class": "Station", "successors": ["Belt"] },
            { "name": "Belt", "class": "Conveyor", "successors": ["Out"] },
            { "name": "Out", "class": "Drain" },
        ]),
    );
    let warnings = load(&text).unwrap().warnings();
    assert!(
        warnings.iter().any(|w| w.pointer == "/instances/0" && w.message.contains("0.8 m wide, and conveyor `Belt` only 0.6 m")),
        "{warnings:#?}"
    );
    let fits = load(&text.replace("\"width\":0.8", "\"width\":0.5")).unwrap().warnings();
    assert!(!fits.iter().any(|w| w.message.contains("conveyor")), "{fits:#?}");
}

/// The conveyor example as a file, with line endings as crabsim writes them.
fn conveyor_example() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/conveyor-line.json");
    std::fs::read_to_string(path).expect("models/conveyor-line.json exists").replace("\r\n", "\n")
}

#[test]
fn the_conveyor_example_is_valid_canonical_and_warns_of_nothing() {
    let text = conveyor_example();
    let model = load(&text).unwrap();
    assert_eq!(model.save(), text, "in canonical form");
    assert!(model.warnings().is_empty(), "{:#?}", model.warnings());
}

#[test]
#[ignore = "writes models/conveyor-line.json in canonical form"]
fn write_the_conveyor_example_canonical() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../models/conveyor-line.json");
    std::fs::write(path, load(&conveyor_example()).unwrap().save()).unwrap();
}

// ---------- Attaching (spec issue 141, PR 3) ----------

/// In -> Feed, a conveyor 4 m straight then a quarter turn of radius 2 to the left rising 0.5 m
/// -> Lift, a 3 m conveyor -> Mill, 2 m long -> Out, each wherever `places` puts it.
fn attach_line() -> crabsim_model::Model {
    load(&file(json!([
        { "name": "In", "class": "Source", "successors": ["Feed"], "position": { "x": -3, "y": 1 } },
        { "name": "Feed", "class": "Conveyor", "successors": ["Lift"], "position": { "x": 0, "y": 0, "z": 1 },
          "attributes": { "path": [{ "straight": 4 }, { "arc": { "radius": 2, "angle": 90, "rise": 0.5 } }] } },
        { "name": "Lift", "class": "Conveyor", "successors": ["Mill"], "position": { "x": 20, "y": 20 }, "attributes": { "path": [{ "straight": 3 }] } },
        { "name": "Mill", "class": "Station", "successors": ["Out"], "position": { "x": 30, "y": 30 }, "attributes": { "dimensions": { "length": 2, "width": 1, "height": 1 } } },
        { "name": "Out", "class": "Drain", "position": { "x": 40, "y": 40 } },
    ])))
    .unwrap()
}

fn assert_placed(placement: crabsim_model::Placement, x: f64, y: f64, z: f64, rotation: f64) {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(
        close(placement.position.x, x) && close(placement.position.y, y) && close(placement.position.z, z) && close(placement.rotation_degrees, rotation),
        "{placement:?}, wanted ({x}, {y}, {z}) turned {rotation}"
    );
}

#[test]
fn a_conveyor_attached_after_another_starts_where_it_ends_heading_its_way() {
    let model = attach_line();
    // Feed ends at (6, 2), heading up the y axis, 1.5 m up.
    assert_placed(model.attach_placement(2, 1).unwrap(), 6.0, 2.0, 1.5, 90.0);
    // Attached the other way, Feed's end lands on Lift's start at (20, 20), heading along x.
    let back = model.attach_placement(1, 2).unwrap();
    // Laid from the origin heading along x, Feed ends at (6, 2) heading 90°, 0.5 m up: turned by
    // -90°, its end (6, 2) becomes (2, -6), so it starts at (18, 26), 0.5 m below Lift.
    assert_placed(back, 18.0, 26.0, -0.5, -90.0);
}

#[test]
fn an_object_without_geometry_attaches_by_its_centre_half_its_length_on() {
    let model = attach_line();
    // Mill after Lift, which ends at (23, 20) heading along x: its centre 1 m on.
    assert_placed(model.attach_placement(3, 2).unwrap(), 24.0, 20.0, 0.0, 0.0);
    // In before Feed, 1 m long by default: its centre 0.5 m before Feed's start, as high.
    assert_placed(model.attach_placement(0, 1).unwrap(), -0.5, 0.0, 1.0, 0.0);
    // Lift before Mill: its end half Mill's length before Mill's centre, turned as Mill is, so
    // its 3 m start at x = 26.
    assert_placed(model.attach_placement(2, 3).unwrap(), 26.0, 30.0, 0.0, 0.0);
}

#[test]
fn attaching_needs_a_connection_a_conveyor_and_a_place() {
    let model = attach_line();
    assert!(model.attach_placement(0, 2).unwrap_err().contains("aren't connected"));
    assert!(model.attach_placement(4, 3).unwrap_err().contains("neither `Out` nor `Mill` is a conveyor"));
    assert!(model.attach_placement(1, 1).unwrap_err().contains("itself"));
    let mut unplaced = attach_line();
    unplaced.instances[2].position = None;
    assert!(unplaced.attach_placement(3, 2).unwrap_err().contains("`Lift` has no place yet"));
}

#[test]
fn a_conveyor_end_away_from_its_neighbour_is_warned_of_on_its_connection() {
    // Nothing in the attach line meets: each warning is on its connection, by how far.
    let connection_warnings = |model: &crabsim_model::Model| -> Vec<(String, String)> {
        model.warnings().into_iter().filter(|w| w.pointer.starts_with("/connections/")).map(|w| (w.pointer, w.message)).collect()
    };
    let mut model = attach_line();
    let warned = connection_warnings(&model);
    let pointers: Vec<&str> = warned.iter().map(|(pointer, _)| pointer.as_str()).collect();
    // In > Feed, Feed > Lift (once, from Feed's end) and Lift > Mill; Mill > Out has no conveyor.
    assert_eq!(pointers, ["/connections/0", "/connections/1", "/connections/2"], "{warned:#?}");
    assert!(warned[0].1.contains("its start doesn't meet `In`") && warned[0].1.contains("In is 2.69 m from where it would meet this end") && warned[0].1.contains("1.00 m lower"), "{}", warned[0].1);
    assert!(warned[1].1.contains("its end doesn't meet `Lift`") && warned[1].1.contains("from Lift's start"), "{}", warned[1].1);
    // Attached, they meet, and nothing is said.
    for (a, b) in [(0, 1), (2, 1), (3, 2)] {
        let placement = model.attach_placement(a, b).unwrap();
        model.place(a, placement);
    }
    assert_eq!(connection_warnings(&model), [], "attached");
    // The window's fits say the same, the start's first.
    let fits: Vec<String> = model.end_fits(2).iter().map(|fit| fit.describe()).collect();
    assert_eq!(fits, ["Start: meets Feed", "End: meets Mill"]);
    // A Station turned against the way MUs go takes them all the same: the window says it is
    // turned, and nothing is warned of.
    model.instances[3].attributes.dimensions.as_mut().unwrap().rotation_degrees += 90.0;
    assert!(model.end_fits(2)[1].describe().contains("turned 90°"), "{:?}", model.end_fits(2));
    assert_eq!(connection_warnings(&model), [], "turned");
}

#[test]
fn a_backward_conveyor_attaches_by_where_its_mus_enter_and_leave() {
    let mut model = attach_line();
    model.instances[2].attributes.direction = Some(crabsim_model::Direction::Backward);
    // Backward, Lift's MUs enter at its path's last point, so its path's last point lands on
    // Feed's end, heading back along it: the path heads down the y axis from (6, 5).
    assert_placed(model.attach_placement(2, 1).unwrap(), 6.0, 5.0, 1.5, -90.0);
    // And placed there, Lift's end of travel is 3 m on from Feed's end.
    model.place(2, model.attach_placement(2, 1).unwrap());
    let description = model.to_description();
    assert!(description.position(2).is_some());
}

// ---------- Load and unload times (ADR 0034) ----------

#[test]
fn a_stations_load_and_unload_times_are_read_saved_and_built() {
    let text = file(json!([
        { "name": "In", "class": "Source", "attributes": { "interval": "1" }, "successors": ["Mill"] },
        { "name": "Mill", "class": "Station", "attributes": { "process_time": "10", "load_time": "2", "unload_time": "3s" }, "successors": ["Out"] },
        { "name": "Out", "class": "Drain" }
    ]));
    let model = load(&text).expect("a valid model");
    let mill = model.resolve(1).unwrap();
    assert_eq!((mill.attributes.load_time, mill.attributes.unload_time), (Some(secs(2)), Some(secs(3))));
    // Saved in its canonical form, as the window shows time.
    let saved = model.save();
    assert!(saved.contains("\"load_time\": \"00:00:02\""), "{saved}");
    assert!(saved.contains("\"unload_time\": \"00:00:03\""), "{saved}");
    assert_eq!(load(&saved).expect("saved again").save(), saved);
    // A Station without them has them at 0 from its built-in class.
    let plain = load(&file(json!([{ "name": "S", "class": "Station" }]))).unwrap();
    assert_eq!(plain.resolve(0).unwrap().attributes.load_time, Some(SimTime::ZERO));
    // Built, each MU takes 15 s: the first leaves at 16 s.
    let (occurrences, state) = run_for(&model.to_description(), 0, secs(40));
    let left: Vec<u64> = occurrences
        .iter()
        .filter(|o| matches!(o.kind, OccurrenceKind::MuLeft { .. }))
        .map(|o| o.time.as_secs())
        .collect();
    assert_eq!(left, [16, 31]);
    assert_eq!(state.objects[1].statistics.time_loading, secs(6));
    assert!(State::of("Station").contains(&State::Loading) && State::of("Station").contains(&State::Unloading));
    assert!(!State::of("Buffer").contains(&State::Loading));
}

#[test]
fn only_a_station_of_capacity_1_has_load_and_unload_times() {
    let station = |attributes: Value| file(json!([{ "name": "S", "class": "Station", "attributes": attributes }]));
    assert!(load(&station(json!({ "capacity": 1, "load_time": "5", "unload_time": "5" }))).is_ok());
    assert!(load(&station(json!({ "capacity": 4, "load_time": "0" }))).is_ok());
    assert_found(&station(json!({ "capacity": 2, "load_time": "5" })), "/instances/0/attributes/load_time", "only a Station of capacity 1");
    assert_found(&station(json!({ "capacity": 2, "unload_time": "5" })), "/instances/0/attributes/unload_time", "only a Station of capacity 1");
    assert_found(&station(json!({ "load_time": "soon" })), "/instances/0/attributes/load_time", "");
    let buffer = file(json!([{ "name": "B", "class": "Buffer", "attributes": { "load_time": "5" } }]));
    assert_found(&buffer, "/instances/0/attributes/load_time", "a Buffer has no attribute `load_time`");
}

// ---------- The Indexing table (ADR 0034) ----------

#[test]
fn an_indexing_tables_places_are_read_saved_and_built() {
    let text = file(json!([
        { "name": "In", "class": "Source", "attributes": { "interval": "1" }, "successors": ["Rotor"] },
        {
            "name": "Rotor",
            "class": "IndexingTable",
            "attributes": { "places": [{ "process_time": "0" }, { "process_time": "10" }, { "process_time": "5s" }, { "process_time": "0" }], "index_time": "2" },
            "successors": ["Out"]
        },
        { "name": "Out", "class": "Drain" }
    ]));
    let model = load(&text).expect("a valid model");
    let rotor = model.resolve(1).unwrap();
    assert_eq!(rotor.attributes.places.as_ref().map(Vec::len), Some(4));
    // Loading at place 1 and unloading at the last by default.
    assert_eq!((rotor.attributes.load_place, rotor.attributes.unload_place, rotor.attributes.index_time), (Some(1), Some(4), Some(secs(2))));
    let saved = model.save();
    assert!(saved.contains("\"process_time\": \"00:00:05\""), "{saved}");
    assert!(saved.contains("\"index_time\": \"00:00:02\""), "{saved}");
    assert_eq!(load(&saved).expect("saved again").save(), saved);
    // A table without places has four that only carry.
    let plain = load(&file(json!([{ "name": "T", "class": "IndexingTable" }]))).unwrap();
    assert_eq!(plain.resolve(0).unwrap().attributes.places.map(|places| places.len()), Some(4));
    // Built, the first MU leaves at 27 s, then one every 12 s: its 10 s place and the index.
    let description = model.to_description();
    assert_eq!(description.kind(1), crabsim::ObjectKind::Station);
    let (occurrences, state) = run_for(&description, 0, secs(52));
    let left: Vec<u64> = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::MuLeft { .. })).map(|o| o.time.as_secs()).collect();
    assert_eq!(left, [27, 39, 51]);
    assert!(state.objects[1].table.is_some());
    assert_eq!(State::of("IndexingTable"), State::of("IndexingTable").iter().copied().filter(|state| !matches!(state, State::Loading | State::Unloading)).collect::<Vec<_>>());
}

#[test]
fn an_indexing_table_loads_and_unloads_at_places_it_has() {
    let table = |attributes: Value| file(json!([{ "name": "T", "class": "IndexingTable", "attributes": attributes }]));
    let three = json!([{ "process_time": "1" }, { "process_time": "2" }, { "process_time": "3" }]);
    assert!(load(&table(json!({ "places": three, "load_place": 2, "unload_place": 2 }))).is_ok(), "loading and unloading at one place goes round once");
    assert_found(&table(json!({ "places": three, "unload_place": 4 })), "/instances/0/attributes/unload_place", "it unloads at place 4, but has only 3 places");
    assert_found(&table(json!({ "load_place": 5 })), "/instances/0/attributes/load_place", "it loads at place 5, but has only 4 places");
    assert_found(&table(json!({ "load_place": 0 })), "/instances/0/attributes/load_place", "from 1");
    assert_found(&table(json!({ "places": [] })), "/instances/0/attributes/places", "at least one");
    assert_found(&table(json!({ "places": [{}] })), "/instances/0/attributes/places/0", "`process_time` is missing");
    assert_found(&table(json!({ "capacity": 3 })), "/instances/0/attributes/capacity", "an IndexingTable has no attribute `capacity`");
    let station = file(json!([{ "name": "S", "class": "Station", "attributes": { "places": three } }]));
    assert_found(&station, "/instances/0/attributes/places", "a Station has no attribute `places`");
}

#[test]
fn a_model_in_its_saved_form_is_what_its_save_reads_back_as() {
    let text = r#"{"format_version":4,"classes":[{"name":"Cells/Mill","parent":"Station"}],"folders":["Spare","Cells","Cells/Late"],"instances":[
        {"name":"In","class":"Source","attributes":{"interval":"10"}},{"name":"Mill","class":"Cells/Mill"},{"name":"Out","class":"Drain"}],"connections":[
        {"from":"Mill","to":"Out","exit":1,"entrance":1},{"from":"In","to":"Mill","exit":1,"entrance":1}]}"#;
    let model = crabsim_model::load(text).unwrap();
    let saved = model.save();
    let form = model.clone().in_saved_form();
    assert_ne!(form, model);
    assert_eq!(form, crabsim_model::load(&saved).unwrap());
    assert_eq!(form.save(), saved);
}

#[test]
fn a_save_takes_other_folders_without_being_written_again() {
    // The description looks like the lines that are searched for, inside a text and further in.
    let text = r#"{"format_version":4,"description":"\n  \"folders\": [\n  \"instances\":","classes":[{"name":"Mill","parent":"Station"}],"instances":[
        {"name":"In","class":"Source"}],"connections":[]}"#;
    let mut model = crabsim_model::load(text).unwrap();
    let mut saved = model.save();
    for folders in [vec!["Cells/\"Late\"".to_string(), "Spare".to_string()], vec!["Spare".to_string()], Vec::new()] {
        saved = crabsim_model::saved_with_folders(&saved, &folders).unwrap();
        model.folders = folders;
        assert_eq!(saved, model.save());
    }
}
