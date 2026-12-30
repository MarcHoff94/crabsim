//! Tables and lists in a model file (ADR 0044, spec issue 403): written and saved in one form,
//! checked before a run, read by lines through `Cycle times[this, mu.class]`, inherited, renamed
//! with what they name, and their rows read from and written to CSV files.

use crabsim::decisions::made;
use crabsim::{Occurrence, OccurrenceType, Recording, SimTime};
use crabsim_model::{load, load_library, load_with_libraries, rows_json, Attribute, DecisionWords, LibraryPlaces, Model, OwnValue, Renamed};
use serde_json::{json, Value};

/// A Source of frames and one of doors, two welding stations with their times in a table, the second
/// also with limits and times of its own, and a list.
fn welding() -> Value {
    json!({
        "format_version": 5,
        "enums": { "Colour": ["red", "blue"] },
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "own_attributes": { "part_no": { "type": "Int", "default": 2 }, "colour": { "type": "Colour" } } } },
            { "name": "Big frame", "parent": "Frame" },
            { "name": "Door", "parent": "MU", "attributes": { "own_attributes": { "part_no": { "type": "Int", "default": 1 }, "colour": { "type": "Colour", "default": "blue" } } } },
            { "name": "Welder", "parent": "Station", "attributes": { "own_attributes": {
                "limits": { "type": "List<Time>", "default": ["30s", "45s"] },
                "times": { "type": "Table", "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }], "default": [["Door", "10s"], ["Frame", "20s"]] },
                "shift": { "type": "Int", "default": 2 },
                "part": { "type": "String", "default": "Lid" }
            } } }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "100", "mu_class": "Big frame" } },
            { "name": "Doors", "class": "Source", "attributes": { "interval": "100", "mu_class": "Door" } },
            { "name": "Weld 1", "class": "Station", "attributes": { "process_time": { "table": "Cycle times[this, mu.class]", "default": "5s" } } },
            { "name": "Weld 2", "class": "Welder", "attributes": { "process_time": { "table": "Cycle times[this, mu.class]", "default": "5s" } } },
            { "name": "Out", "class": "Drain" },
            { "name": "Cycle times", "class": "Table", "attributes": {
                "columns": [{ "name": "Part", "type": "Class<MU>" }, { "object": "Weld 1", "type": "Time" }, { "object": "Weld 2", "type": "Time" }],
                "rows": [["Frame", "45s", "50s"], ["Door", "30s", "35s"]]
            } },
            { "name": "Limits", "class": "List", "attributes": { "value_type": "Time", "rows": ["11s", "12s"] } }
        ],
        "connections": [
            { "from": "Frames", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Doors", "to": "Weld 1", "exit": 1, "entrance": 2 },
            { "from": "Weld 1", "to": "Weld 2", "exit": 1, "entrance": 1 },
            { "from": "Weld 2", "to": "Out", "exit": 1, "entrance": 1 }
        ]
    })
}

const TABLE: usize = 5;

/// The file with Weld 2 deciding its process time by these lines.
fn with_lines(lines: &[&str]) -> Value {
    let mut file = welding();
    file["instances"][3]["attributes"]["process_time"] = json!({ "rules": lines, "default": "5s" });
    file
}

fn with_table(attributes: Value) -> Value {
    let mut file = welding();
    for (name, value) in attributes.as_object().unwrap() {
        file["instances"][TABLE]["attributes"][name] = value.clone();
    }
    file
}

fn model(file: &Value) -> Model {
    load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn problems(file: &Value) -> Vec<String> {
    load(&file.to_string()).err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn one_problem(file: &Value) -> String {
    let found = problems(file);
    assert_eq!(found.len(), 1, "{found:#?}");
    found[0].clone()
}

/// What each decision of a run said, up to `until` seconds, and how the run ended.
fn decided(model: &Model, until: u64) -> (Vec<DecisionWords>, Result<(), String>) {
    let mut run = model.to_description().build(0);
    run.set_recording(Recording::only(&[OccurrenceType::Decided]));
    let mut occurrences: Vec<Occurrence> = run.init().unwrap();
    let ended = run.advance_to(SimTime::from_secs(until)).map(|more| occurrences.extend(more)).map_err(|error| error.to_string());
    let names = model.decision_names();
    (made(&occurrences, &run.take_decisions()).iter().map(|made| names.words(made)).collect(), ended)
}

/// The time a decision gave: `a process time of 00:00:45`.
fn time_of(words: &DecisionWords) -> String {
    words.answer.replace("a process time of ", "")
}

/// The times `station` gave the first frame and the first door.
fn times(file: &Value, station: &str) -> (String, String) {
    let (decided, ended) = decided(&model(file), 400);
    assert_eq!(ended, Ok(()));
    let time = |class: &str| decided.iter().find(|words| words.object == station && words.class == class).map(time_of).unwrap();
    (time("Big frame"), time("Door"))
}

fn as_times(times: (&str, &str)) -> (String, String) {
    (times.0.to_string(), times.1.to_string())
}

/// The file as crabsim saves it.
fn saved(file: &Value) -> Value {
    serde_json::from_str(&model(file).save()).unwrap()
}

// ---------- In the file ----------

#[test]
fn a_table_is_saved_in_one_form_with_a_row_on_each_line() {
    let text = model(&welding()).save();
    assert!(text.contains("          [\"Frame\", \"00:00:45\", \"00:00:50\"],\n          [\"Door\", \"00:00:30\", \"00:00:35\"]\n"), "{text}");
    assert_eq!(model(&serde_json::from_str(&text).unwrap()).save(), text, "a saved file is saved the same");
    assert_eq!(crabsim_model::fixed_form(serde_json::from_str(&text).unwrap()), text, "and is in its fixed form");
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["instances"][2]["attributes"]["process_time"], json!({ "table": "Cycle times[this, mu.class]", "default": "00:00:05" }));
    assert_eq!(file["instances"][6]["attributes"], json!({ "value_type": "Time", "rows": ["00:00:11", "00:00:12"] }));
    let own = &file["classes"][3]["attributes"]["own_attributes"];
    assert_eq!(own["limits"], json!({ "type": "List<Time>", "default": ["00:00:30", "00:00:45"] }));
    assert_eq!(own["times"]["default"], json!([["Door", "00:00:10"], ["Frame", "00:00:20"]]));
}

#[test]
fn every_part_of_a_table_is_written_back() {
    let file = with_table(json!({
        "row_index": "No",
        "reset_to_default": false,
        "row_limit": 500,
        "columns": [
            { "name": "No", "type": "Int" }, { "object": "Weld 1", "type": "Time" }, { "object": "Weld 2", "type": "Time" }, { "class": "Frame", "type": "Colour" },
            { "name": "Where", "type": "Object<Welder>" }, { "name": "What", "type": "Class" }, { "name": "Share", "type": "Share" }, { "name": "Long", "type": "Length" },
            { "name": "Yes", "type": "Bool" }, { "name": "Note", "type": "String" },
            { "name": "Steps", "type": "Table", "row_index": "none", "columns": [{ "name": "At", "type": "Object" }, { "name": "For", "type": "Time" }] },
            { "name": "Waits", "type": "List<Time>" }
        ],
        "rows": [
            [2, "45s", "50s", "red", "Weld 2", "Station", "50%", "1.5 m", true, "one, two", [["Weld 1", "3s"], ["Out", null]], ["1min", null]],
            [1, "30s", "35s", null, null, null, null, null, null, null, null, []]
        ]
    }));
    let mut file = file;
    for station in [2, 3] {
        file["instances"][station]["attributes"]["process_time"]["table"] = json!("Cycle times[this, mu.part_no]");
    }
    let table = saved(&file)["instances"][TABLE]["attributes"].clone();
    assert_eq!(table["rows"][0], json!([2, "00:00:45", "00:00:50", "red", "Weld 2", "Station", "50%", 1.5, true, "one, two", [["Weld 1", "00:00:03"], ["Out", null]], ["00:01:00", null]]));
    assert_eq!(table["rows"][1], json!([1, "00:00:30", "00:00:35", null, null, null, null, null, null, null, null, []]));
    assert_eq!(table["columns"], file["instances"][TABLE]["attributes"]["columns"]);
    assert_eq!((&table["row_index"], &table["reset_to_default"], &table["row_limit"]), (&json!("No"), &json!(false), &json!(500)));
    assert_eq!(times(&file, "Weld 1"), as_times(("00:00:45", "00:00:30")));
}

#[test]
fn an_empty_table_and_list_are_there_with_no_more_than_their_names() {
    let mut file = welding();
    file["instances"].as_array_mut().unwrap().extend([json!({ "name": "Empty", "class": "Table" }), json!({ "name": "None", "class": "List" })]);
    assert_eq!(problems(&file), Vec::<String>::new());
    assert_eq!(decided(&model(&file), 100).1, Ok(()));
}

// ---------- Read by lines ----------

#[test]
fn a_process_time_is_read_for_the_station_and_the_mus_class_or_the_nearest_above_it() {
    assert_eq!(times(&welding(), "Weld 1"), as_times(("00:00:45", "00:00:30")));
    assert_eq!(times(&welding(), "Weld 2"), as_times(("00:00:50", "00:00:35")));
    // A row of its own goes before the parent's.
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["rows"].as_array_mut().unwrap().push(json!(["Big frame", "1min", "2min"]));
    assert_eq!(times(&file, "Weld 1").0, "00:01:00");
}

#[test]
fn a_line_reads_a_cell_by_every_kind_of_entry() {
    let read = |line: &str| times(&with_lines(&[line]), "Weld 2");
    let both = |time: &str| as_times((time, time));
    assert_eq!(read("otherwise Cycle times[Weld 1, mu.class]"), as_times(("00:00:45", "00:00:30")), "a column by its heading");
    assert_eq!(read("otherwise Cycle times[this, Door]"), both("00:00:35"), "a row by its entry");
    assert_eq!(read("otherwise Cycle times[this, Big frame]"), both("00:00:50"), "a class without a row by the one above it");
    assert_eq!(read("otherwise Cycle times[#2, #2]"), both("00:00:30"), "both by number");
    assert_eq!(read("otherwise Cycle times[this, #1]"), both("00:00:50"));
    assert_eq!(read("otherwise Limits[#2]"), both("00:00:12"), "a list's value");
    assert_eq!(read("otherwise this.limits[#1]"), both("00:00:30"), "an attribute's");
    assert_eq!(read("otherwise Weld 2.times[Time, mu.class]"), as_times(("00:00:20", "00:00:10")));
    let mixed = with_lines(&["when class = Door then 7s", "when Cycle times[Weld 1, mu.class] >= 45s then this.times[Time, Door]", "otherwise default"]);
    assert_eq!(times(&mixed, "Weld 2"), as_times(("00:00:10", "00:00:07")), "beside other lines, and in a condition");
}

#[test]
fn a_table_in_a_cell_is_read_through_it() {
    let mut file = with_lines(&["otherwise Cycle times[Steps, mu.class][For, this]"]);
    file["instances"][TABLE]["attributes"] = json!({
        "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Steps", "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "For", "type": "Time" }] }],
        "rows": [["Frame", [["Weld 1", "1s"], ["Weld 2", "2s"]]], ["Door", [["Weld 2", "3s"]]]]
    });
    file["instances"][2]["attributes"] = json!({ "process_time": "1s" });
    assert_eq!(times(&file, "Weld 2"), as_times(("00:00:02", "00:00:03")));
    // One without the row is told before the run.
    file["instances"][3]["attributes"]["process_time"]["rules"] = json!(["otherwise Cycle times[Steps, mu.class][For, Weld 1]"]);
    assert_eq!(one_problem(&file), "/instances/3/attributes/process_time/rules/0: for an MU of class `Door`: `Cycle times[Steps, mu.class]` has no row `Weld 1`");
}

#[test]
fn a_distributions_line_compares_a_cell() {
    let mut file = welding();
    file["instances"][2]["attributes"]["distribution"] = json!({ "rules": ["when Cycle times[Weld 1, mu.class] > 40s then to Out", "otherwise to Weld 2"], "default": "round_robin" });
    file["connections"].as_array_mut().unwrap().push(json!({ "from": "Weld 1", "to": "Out", "exit": 2, "entrance": 2 }));
    let (decided, ended) = decided(&model(&file), 400);
    assert_eq!(ended, Ok(()));
    let frame = decided.iter().find(|words| words.by == "rules" && words.class == "Big frame" && words.answer.starts_with("to ")).unwrap();
    assert_eq!((frame.answer.as_str(), frame.read.as_slice()), ("to Out", &["line 1: Cycle times[Weld 1, #1] = 00:00:45".to_string()][..]));
}

// ---------- Cells that aren't there ----------

#[test]
fn a_cell_the_model_alone_shows_missing_is_a_problem_before_the_run() {
    let at = "/instances/3/attributes/process_time/rules/0: ";
    let missing = |line: &str| one_problem(&with_lines(&[line])).replace(at, "");
    assert_eq!(missing("otherwise Cycle times[Weld 3, mu.class]"), "`Cycle times` has no column `Weld 3`: did you mean `Weld 1`?");
    assert_eq!(missing("otherwise Cycle times[this, #3]"), "`Cycle times` has no row #3: it has 2");
    assert_eq!(missing("otherwise Limits[#3]"), "`Limits` has no row #3: it has 2");
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["rows"][1][1] = Value::Null;
    assert_eq!(one_problem(&file), "/instances/2/attributes/process_time/table: for an MU of class `Door`: the cell `Cycle times[this, mu.class]` is empty");
    file["instances"][TABLE]["attributes"]["rows"].as_array_mut().unwrap().remove(1);
    let found = problems(&file);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].ends_with("for an MU of class `Door`: `Cycle times` has no row for the class or one above it"), "{found:#?}");
    // A line before it takes the doors, so it is never read for one.
    file["instances"][2]["attributes"]["process_time"] = json!({ "rules": ["when class = Door then 1s", "otherwise Cycle times[this, mu.class]"], "default": "5s" });
    file["instances"][3]["attributes"]["process_time"] = json!("5s");
    assert_eq!(problems(&file), Vec::<String>::new());
}

#[test]
fn a_cell_only_the_run_shows_missing_is_a_warning_and_ends_the_run_naming_it() {
    let mut file = with_lines(&["when mu.colour = red then 1s", "otherwise Cycle times[this, mu.class]"]);
    file["instances"][TABLE]["attributes"]["rows"][1][2] = Value::Null;
    let model = model(&file);
    let warned: Vec<String> = model.warnings().iter().map(|warning| warning.message.clone()).collect();
    assert!(warned.iter().any(|message| message.contains("for an MU of class `Door`: the cell `Cycle times[this, mu.class]` is empty")), "{warned:#?}");
    let ended = decided(&model, 400).1.unwrap_err();
    assert!(ended.contains("table \"Cycle times\" had no value for MU 2 in column \"Weld 2\", row \"Door\""), "{ended}");
}

#[test]
fn a_line_with_a_mistake_leaves_the_cells_after_it_unjudged() {
    let mut file = with_lines(&["when class = Dor then 1s", "otherwise Cycle times[this, mu.class]"]);
    file["instances"][TABLE]["attributes"]["rows"][1][2] = Value::Null;
    assert!(one_problem(&file).starts_with("/instances/3/attributes/process_time/rules/0: "));
}

// ---------- What can be wrong ----------

#[test]
fn a_cell_that_isnt_of_its_column_is_a_problem_where_it_is() {
    let wrong = |row: usize, at: usize, value: Value| {
        let mut file = welding();
        file["instances"][TABLE]["attributes"]["rows"][row][at] = value;
        problems(&file).into_iter().find(|problem| problem.starts_with(&format!("/instances/5/attributes/rows/{row}/{at}: "))).unwrap_or_else(|| panic!("{:#?}", problems(&file)))
    };
    assert!(wrong(0, 1, json!("soon")).contains("\"soon\" is not a Time"), "{}", wrong(0, 1, json!("soon")));
    assert!(wrong(0, 0, json!("Fram")).contains("did you mean `Frame`?"), "{}", wrong(0, 0, json!("Fram")));
    assert!(wrong(0, 0, json!("Station")).contains("Station"), "a class of objects isn't one of MUs");
    assert!(wrong(1, 0, json!("Frame")).contains("rows 1 and 2 both have \"Frame\" in the row index `Part`"), "{}", wrong(1, 0, json!("Frame")));
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["rows"][0] = json!(["Frame", "45s"]);
    assert!(problems(&file).iter().any(|problem| problem.starts_with("/instances/5/attributes/rows/0: this row has 2 cells, and the table 3 columns")), "{:#?}", problems(&file));
    let mut file = welding();
    file["instances"][6]["attributes"]["rows"] = json!(["11s", 4.5, "red"]);
    assert!(one_problem(&file).starts_with("/instances/6/attributes/rows/2: \"red\" is not a Time"), "{}", one_problem(&file));
}

#[test]
fn a_column_that_cant_be_is_a_problem() {
    let of = |columns: Value| one_problem(&with_table(json!({ "columns": columns, "rows": [] })));
    let part = json!({ "name": "Part", "type": "Class<MU>" });
    // What the lines read is gone too: the table is one no line reads.
    let of = |column: Value| {
        let mut file = welding();
        file["instances"][2]["attributes"] = json!({});
        file["instances"][3]["attributes"] = json!({});
        file["instances"][TABLE]["attributes"] = json!({ "columns": [part, column] });
        let _ = &of;
        one_problem(&file)
    };
    let at = "/instances/5/attributes/columns/1";
    assert_eq!(of(json!({ "object": "Weld 9", "type": "Time" })), format!("{at}/object: there is no object `Weld 9`: did you mean `Weld 1`?"));
    assert_eq!(of(json!({ "class": "Fram", "type": "Time" })), format!("{at}/class: there is no class `Fram`: did you mean `Frame`?"));
    assert!(of(json!({ "name": "Part", "type": "Time" })).starts_with(&format!("{at}/name: columns 1 and 2 are both headed `Part`")));
    assert!(of(json!({ "name": "a,b", "type": "Time" })).starts_with(&format!("{at}/name: ")));
    assert!(of(json!({ "name": "this", "type": "Time" })).starts_with(&format!("{at}/name: ")));
    assert!(of(json!({ "type": "Time" })).starts_with(&format!("{at}: a column needs its heading")));
    assert!(of(json!({ "name": "T" })).starts_with(&format!("{at}: `type` is missing")));
    assert!(of(json!({ "name": "T", "type": "Tiem" })).starts_with(&format!("{at}/type: ")));
    assert!(of(json!({ "name": "T", "type": "Function" })).starts_with(&format!("{at}/type: ")));
    assert!(of(json!({ "name": "T", "type": "Time", "columns": [] })).starts_with(&format!("{at}/columns: only a column of type Table has `columns`")));
    assert!(of(json!({ "name": "T", "class": "Frame", "type": "Time" })).starts_with(&format!("{at}/class: a column has one heading")));
}

#[test]
fn a_table_is_nowhere_an_object_mus_go_through_would_be() {
    let mut file = welding();
    file["connections"].as_array_mut().unwrap().push(json!({ "from": "Weld 2", "to": "Cycle times", "exit": 2, "entrance": 1 }));
    assert!(one_problem(&file).contains("table"), "{}", one_problem(&file));
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["process_time"] = json!("4s");
    assert!(one_problem(&file).starts_with("/instances/5/attributes/process_time: "), "{}", one_problem(&file));
    // It isn't one of the objects a class of all of them stands for, and it gives no warning.
    assert_eq!(model(&welding()).warnings().iter().filter(|warning| warning.name.as_deref() == Some("Cycle times")).count(), 0);
    // Nor does it take floor: a Station may stand on its icon.
    let mut file = welding();
    file["instances"][TABLE]["position"] = json!({ "x": 1, "y": 1 });
    file["instances"][6]["position"] = json!({ "x": 1, "y": 1 });
    file["instances"][2]["position"] = json!({ "x": 1, "y": 1 });
    assert_eq!(model(&file).warnings(), []);
    let mut file = welding();
    file["expectations"] = json!([{ "id": "e", "text": "Cycle times.mus_in since start > 1", "scenarios": ["Normal"] }]);
    file["scenarios"] = json!([{ "name": "Normal" }]);
    assert!(one_problem(&file).contains("table"), "{}", one_problem(&file));
}

#[test]
fn a_lookup_that_cant_be_read_says_why() {
    let at = "/instances/3/attributes/process_time/rules/0: ";
    let wrong = |line: &str| one_problem(&with_lines(&[line])).replace(at, "");
    assert!(wrong("otherwise Cycle time[this, mu.class]").contains("did you mean `Cycle times`?"), "{}", wrong("otherwise Cycle time[this, mu.class]"));
    assert!(wrong("otherwise Weld 1[this, mu.class]").contains("Weld 1"), "{}", wrong("otherwise Weld 1[this, mu.class]"));
    assert!(wrong("otherwise Cycle times[Part, mu.class]").contains("a process time is a Time"), "{}", wrong("otherwise Cycle times[Part, mu.class]"));
    assert!(wrong("otherwise Limits[this, #1]").contains("Limits"), "{}", wrong("otherwise Limits[this, #1]"));
    assert_eq!(wrong("otherwise this.limits[this.shift]"), "`this.limits` is a list, so `this.shift` finds no row of it: read one by its place, such as `#1`");
    assert!(wrong("otherwise this.speeds[#1]").contains("speeds"), "{}", wrong("otherwise this.speeds[#1]"));
    assert!(wrong("otherwise Cycle times[this, mu.colour]").contains("Colour"), "{}", wrong("otherwise Cycle times[this, mu.colour]"));
}

#[test]
fn a_scenario_sets_a_time_over_a_table_but_no_share_of_it() {
    let with = |row: Value| {
        let mut file = welding();
        file["scenarios"] = json!([{ "name": "Slower", "changes": [row] }]);
        let in_scenario = model(&file).in_scenario("Slower").unwrap();
        in_scenario.err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect::<Vec<_>>()
    };
    assert_eq!(with(json!({ "attribute": "process_time", "objects": ["Weld 1"], "value": "20s" })), Vec::<String>::new());
    let found = with(json!({ "attribute": "process_time", "objects": ["Weld 1"], "value": "+10%" }));
    assert_eq!(found, ["/scenarios/0/changes/0/objects/0: `Weld 1`'s process time comes from the table's cell `Cycle times[this, mu.class]`, which a value in percent can't change: write a time"]);
    let found = with(json!({ "attribute": "process_time", "classes": ["Table"], "value": "20s" }));
    assert_eq!(found, ["/scenarios/0/changes/0/classes/0: `Table` is a class of tables, which a scenario can't change"]);
}

#[test]
fn what_a_station_can_do_is_worked_out_from_the_times_its_table_may_give() {
    let mut file = welding();
    file["scenarios"] = json!([{ "name": "Day", "length": "1d" }]);
    file["expectations"] = json!([
        { "id": "little", "text": "Out.mus_in since start >= 1500", "scenarios": ["Day"] },
        { "id": "much", "text": "Out.mus_in since start >= 1900", "scenarios": ["Day"] },
        { "id": "far", "text": "Weld 2.mus_in since start >= 3000", "scenarios": ["Day"] }
    ]);
    let warned = |file: &Value| model(file).scenario_bounds("Day").iter().filter_map(|warning| warning.name.clone()).collect::<Vec<_>>();
    // Weld 1 takes 30 s at least, and the Sources make 1,728 at most.
    assert_eq!(warned(&file), ["much", "far"]);
    // With slower cells it takes 90 s at least: 960 in a day.
    file["instances"][TABLE]["attributes"]["rows"] = json!([["Frame", "90s", "50s"], ["Door", "100s", "35s"]]);
    assert_eq!(warned(&file), ["little", "much", "far"]);
}

// ---------- Inheritance ----------

#[test]
fn columns_and_rows_are_each_inherited_as_a_whole() {
    let mut file = welding();
    let table = file["instances"][TABLE].clone();
    let mut class = table["attributes"].clone();
    // A class's columns can't name an object, which only a model has.
    class["columns"][1] = json!({ "name": "First", "type": "Time" });
    class["columns"][2] = json!({ "name": "Second", "type": "Time" });
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Times", "parent": "Table", "attributes": class }));
    file["instances"][TABLE] = json!({ "name": "Cycle times", "class": "Times" });
    file["instances"][2]["attributes"]["process_time"]["table"] = json!("Cycle times[First, mu.class]");
    file["instances"][3]["attributes"]["process_time"]["table"] = json!("Cycle times[Second, mu.class]");
    assert_eq!(times(&file, "Weld 1"), as_times(("00:00:45", "00:00:30")));
    file["instances"][TABLE]["attributes"] = json!({ "rows": [["MU", "1s", "2s"]] });
    assert_eq!(times(&file, "Weld 2"), as_times(("00:00:02", "00:00:02")), "its own rows replace the class's, whose columns stay");
    let model = model(&file);
    let resolved = model.resolve(TABLE).unwrap();
    assert!(matches!(resolved.origin(Attribute::Rows), crabsim_model::Origin::Instance));
    assert!(matches!(resolved.origin(Attribute::Columns), crabsim_model::Origin::Class(class) if class == "Times"));
}

#[test]
fn an_own_attributes_rows_are_given_anew_by_an_instance() {
    let mut file = with_lines(&["otherwise this.times[Time, mu.class]"]);
    file["instances"][3]["attributes"]["times"] = json!([["MU", "9s"]]);
    assert_eq!(times(&file, "Weld 2"), as_times(("00:00:09", "00:00:09")));
    file["instances"][3]["attributes"]["times"] = json!([["MU", "9s", 3]]);
    assert!(one_problem(&file).starts_with("/instances/3/attributes/times/0: this row has 3 cells"), "{}", one_problem(&file));
}

// ---------- Renaming ----------

/// The file with `from` renamed, as a file and, for a class, in the model read from it: both say
/// the same.
fn renamed(file: &Value, what: Renamed, from: &str, to: &str) -> Value {
    let mut in_file = saved(file);
    let missed = crabsim_model::rename_in_file(&mut in_file, what, from, to);
    assert!(missed.is_empty(), "{missed:?}");
    let in_file = saved(&in_file);
    if what == Renamed::Class {
        let mut in_model = model(file);
        in_model.rename_class(from, to);
        assert_eq!(serde_json::from_str::<Value>(&in_model.save()).unwrap(), in_file);
    }
    in_file
}

#[test]
fn a_rename_carries_into_headings_cells_and_lookups() {
    let mut file = with_lines(&["when class = Door then Cycle times[Weld 1, Door]", "otherwise Cycle times[this, mu.class]"]);
    file["instances"][TABLE]["attributes"]["columns"].as_array_mut().unwrap().extend([json!({ "class": "Door", "type": "Object" }), json!({ "name": "Weld 1 and Door", "type": "String" })]);
    file["instances"][TABLE]["attributes"]["rows"] = json!([["Frame", "45s", "50s", "Weld 1", "Door"], ["Door", "30s", "35s", null, "Weld 1"]]);
    let table = |file: &Value| file["instances"][TABLE].clone();
    let line = |file: &Value| file["instances"][3]["attributes"]["process_time"]["rules"][0].clone();

    let object = renamed(&file, Renamed::Instance, "Weld 1", "Robot (left)");
    assert_eq!(table(&object)["attributes"]["columns"][1], json!({ "object": "Robot (left)", "type": "Time" }));
    assert_eq!(table(&object)["attributes"]["columns"][4]["name"], "Weld 1 and Door", "a heading of its own is a text");
    assert_eq!(table(&object)["attributes"]["rows"][0], json!(["Frame", "00:00:45", "00:00:50", "Robot (left)", "Door"]));
    assert_eq!(table(&object)["attributes"]["rows"][1][4], "Weld 1", "and so is a String cell");

    let object = renamed(&file, Renamed::Instance, "Weld 1", "Robot 1");
    assert_eq!(line(&object), "when class = Door then Cycle times[Robot 1, Door]");
    let object = renamed(&file, Renamed::Instance, "Cycle times", "Times (all)");
    assert_eq!(line(&object), "when class = Door then Times (all)[Weld 1, Door]");
    assert_eq!(object["instances"][2]["attributes"]["process_time"]["table"], "Times (all)[this, mu.class]");

    let class = renamed(&file, Renamed::Class, "Door", "Parts/Side door");
    assert_eq!(table(&class)["attributes"]["columns"][3]["class"], "Parts/Side door");
    assert_eq!(table(&class)["attributes"]["rows"][1][0], "Parts/Side door");
    assert_eq!(line(&class), "when class = Parts/Side door then Cycle times[Weld 1, Parts/Side door]");
    let own = &class["classes"].as_array().unwrap().iter().find(|class| class["name"] == "Welder").unwrap()["attributes"]["own_attributes"]["times"];
    assert_eq!(own["default"][0][0], "Parts/Side door");
}

#[test]
fn an_enum_and_its_words_are_renamed_in_a_tables_columns_and_cells() {
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["columns"].as_array_mut().unwrap().push(json!({ "name": "Colour", "type": "Colour" }));
    file["instances"][TABLE]["attributes"]["rows"] = json!([["Frame", "45s", "50s", "red"], ["Door", "30s", "35s", "blue"]]);
    file["instances"][6]["attributes"] = json!({ "value_type": "Colour", "rows": ["blue", "red"] });
    let mut file = saved(&file);
    assert!(crabsim_model::rename_enum_word_in_file(&mut file, "Colour", "blue", "navy").is_empty());
    crabsim_model::rename_enum_in_file(&mut file, "Colour", "Paint");
    let file = saved(&file);
    assert_eq!(file["instances"][TABLE]["attributes"]["columns"][3], json!({ "name": "Colour", "type": "Paint" }));
    assert_eq!(file["instances"][TABLE]["attributes"]["rows"][1][3], "navy");
    assert_eq!(file["instances"][6]["attributes"], json!({ "value_type": "Paint", "rows": ["navy", "red"] }));
}

// ---------- CSV files ----------

/// The columns of `welding`'s table, and what reading `text` as a CSV file of its rows gives.
fn read_csv(text: &str) -> Result<Value, Vec<String>> {
    let columns = model(&welding()).open_table("Cycle times").unwrap().columns;
    crabsim_model::rows_of_csv(text.as_bytes(), &columns).map(|rows| rows_json(&rows))
}

/// The columns of a List of `kind`.
fn list_of(kind: &str) -> crabsim_model::Columns {
    let mut file = welding();
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Rests", "class": "List", "attributes": { "value_type": kind } }));
    model(&file).open_table("Rests").unwrap().columns
}

#[test]
fn rows_are_read_from_a_csv_file_by_their_headings() {
    assert_eq!(read_csv("Weld 2,Part,Weld 1\n50s,Frame,45s\n00:00:35,Door,30s\n"), Ok(json!([["Frame", "00:00:45", "00:00:50"], ["Door", "00:00:30", "00:00:35"]])));
    // As a German Excel writes one, with an empty cell, and seconds with a decimal comma.
    assert_eq!(read_csv("\u{feff}Part;Weld 1;Weld 2\r\nFrame;\"45 s\";\r\nDoor;47,5;35s\r\n"), Ok(json!([["Frame", "00:00:45", null], ["Door", "00:00:47.500", "00:00:35"]])));

    // With commas between the cells it is two of them, told of rather than cut off, in a List's too.
    let found = read_csv("Part,Weld 1,Weld 2\nFrame,45s,47,5\nDoor,30s,35s\n").unwrap_err();
    assert!(found.len() == 1 && found[0].contains("line 2: `5` belongs to no column") && found[0].contains("47.5"), "{found:?}");
    let found = crabsim_model::rows_of_csv(b"47,5\n50\n", &list_of("Time")).unwrap_err();
    assert!(found.len() == 1 && found[0].contains("line 1: `5` belongs to no column: a list has one value a line"), "{found:?}");
    assert_eq!(crabsim_model::rows_of_csv(b"47.5\n50\n", &list_of("Time")).map(|rows| rows_json(&rows)), Ok(json!(["00:00:47.500", "00:00:50"])));

    for (text, says) in [("Part,Weld 1\nFrame,45s\n", "Weld 2"), ("Part,Weld 1,Weld 2\nFrame,45s,50s\nDoor,soon,35s\n", ", line 3, column `Weld 1`"), ("", "is empty")] {
        let found = read_csv(text).unwrap_err();
        assert!(found.len() == 1 && found[0].contains(says), "{found:?}");
    }
    assert_eq!(crabsim_model::cells_of_csv(b"Part;Time\n\nFrame;1,5\n").unwrap(), [["Part", "Time"], ["Frame", "1,5"]]);
}

#[test]
fn rows_written_as_a_csv_file_are_read_back_the_same() {
    let mut file = with_table(json!({
        "columns": [{ "name": "Part", "type": "String" }, { "name": "Wear; in %", "type": "Share" }, { "object": "Weld 1", "type": "Time" }, { "name": "Long", "type": "Length" }, { "name": "On", "type": "Bool" }, { "name": "Weight", "type": "Float" }],
        "rows": [["a \"big\"; one, really", "97.5%", "47.5", "1.2 m", true, -0.25], ["two\nlines", null, "2d", null, false, 1234567.5], ["1.5", "100%", null, "2 m", null, 3]]
    }));
    for station in [2, 3] {
        file["instances"][station]["attributes"]["process_time"] = json!("5s");
    }
    let table = model(&file).open_table("Cycle times").unwrap();
    for separator in [',', ';', '\t'] {
        let text = crabsim_model::csv_of_rows(&table.rows, &table.columns, separator).unwrap();
        assert_eq!(crabsim_model::rows_of_csv(text.as_bytes(), &table.columns).as_ref(), Ok(&table.rows), "{text}");
        assert_eq!(crabsim_model::csv_separator(&text), separator, "{text}");
        assert_eq!((text.starts_with('\u{feff}'), text.contains("-0,25"), text.contains("1.5")), (true, separator == ';', true), "{text}");
    }
    let list = |values: &[Option<&str>]| {
        let values: Vec<_> = values.iter().map(|value| value.map(|text| OwnValue::Text(text.into()))).collect();
        crabsim_model::csv_of_rows(&values, &list_of("String"), ',')
    };
    assert_eq!(list(&[Some("a"), Some("b")]).unwrap(), "\u{feff}a\r\nb\r\n");
    // What a file can't hold is refused rather than lost.
    assert!(list(&[Some("a"), None, Some("b")]).unwrap_err().starts_with("row 2 "));
    assert!(list(&[Some(" a")]).unwrap_err().starts_with("row 1: "));
    file["instances"][TABLE]["attributes"] = json!({ "columns": [{ "name": "Waits", "type": "List<Time>" }], "row_index": "none" });
    let nested = model(&file).open_table("Cycle times").unwrap();
    assert!(crabsim_model::csv_of_rows(&nested.rows, &nested.columns, ',').unwrap_err().contains("tables or lists"));
}

#[test]
fn one_column_alone_is_written_so_that_its_decimal_comma_is_known() {
    let time = |millis| OwnValue::Time(crabsim::SimTime::from_millis(millis));
    for (kind, values) in [("Float", [OwnValue::Number(1.0), OwnValue::Number(47.5)]), ("Time", [time(47_500), time(1_000)]), ("Share", [OwnValue::Share(0.1234567), OwnValue::Share(1.0)])] {
        let values = values.map(Some);
        for separator in [',', ';', '\t'] {
            let text = crabsim_model::csv_of_rows(&values, &list_of(kind), separator).unwrap();
            assert_eq!(crabsim_model::rows_of_csv(text.as_bytes(), &list_of(kind)).unwrap()[..], values, "{text}");
        }
        assert_eq!(crabsim_model::csv_separator(&crabsim_model::csv_of_rows(&values, &list_of(kind), ';').unwrap()), ';');
    }
    let mut table = with_table(json!({ "columns": [{ "name": "Wear", "type": "Float" }], "row_index": "none", "rows": [[0.5]] }));
    for station in [2, 3] {
        table["instances"][station]["attributes"]["process_time"] = json!("5s");
    }
    let table = model(&table).open_table("Cycle times").unwrap();
    assert_eq!(crabsim_model::csv_of_rows(&table.rows, &table.columns, ';').unwrap(), "\u{feff}Wear;\r\n\"0,5\";\r\n");
}

#[test]
fn a_row_a_csv_file_cant_hold_is_named_with_the_reason() {
    let number = |value: f64| Some(OwnValue::Number(value));
    let refused = |values: &[Option<OwnValue>], columns: &crabsim_model::Columns| crabsim_model::csv_of_rows(values, columns, ',').unwrap_err();
    let why = refused(&[number(1.0), number(2.0), Some(OwnValue::Text("soon".into())), number(4.0)], &list_of("Float"));
    assert!(why.starts_with("row 3: ") && why.contains("soon"), "{why}");
    let table = model(&welding()).open_table("Cycle times").unwrap();
    let mut rows = table.rows.to_vec();
    let Some(OwnValue::List(cells)) = &rows[1] else { panic!("a row") };
    rows[1] = Some(OwnValue::List(cells.iter().cloned().chain([number(5.0)]).collect()));
    let why = refused(&rows, &table.columns);
    assert!(why.starts_with("row 2 has 4 cells"), "{why}");
}

#[test]
fn a_table_notes_its_csv_file_and_reads_nothing_by_it() {
    let mut file = welding();
    file["instances"][TABLE]["attributes"]["csv_file"] = json!("gone/times.csv");
    let with = model(&file);
    assert_eq!(with.open_table("Cycle times").unwrap().csv_file.as_deref(), Some("gone/times.csv"));
    assert_eq!(times(&file, "Weld 1"), times(&welding(), "Weld 1"));
    assert_eq!(saved(&file)["instances"][TABLE]["attributes"]["csv_file"], "gone/times.csv");
    file["instances"][TABLE]["attributes"]["csv_file"] = json!("times.txt");
    assert!(one_problem(&file).starts_with("/instances/5/attributes/csv_file: "));
    // A class's file goes with the class's rows, and not with those of an instance's own.
    file = welding();
    let mut attributes = file["instances"][TABLE]["attributes"].take();
    attributes["csv_file"] = json!("class.csv");
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Shared times", "parent": "Table", "attributes": attributes.clone() }));
    file["instances"][TABLE]["class"] = json!("Shared times");
    file["instances"][TABLE]["attributes"] = json!({});
    assert_eq!(model(&file).open_table("Cycle times").unwrap().csv_file.as_deref(), Some("class.csv"));
    file["instances"][TABLE]["attributes"]["rows"] = attributes["rows"].clone();
    assert_eq!(model(&file).open_table("Cycle times").unwrap().csv_file, None);
    file["instances"][TABLE]["attributes"]["csv_file"] = json!("own.csv");
    assert_eq!(model(&file).open_table("Cycle times").unwrap().csv_file.as_deref(), Some("own.csv"));
    // Rows are given in the model, never by a file.
    file = welding();
    file["instances"][TABLE]["attributes"]["rows"] = json!({ "file": "times.csv" });
    let found = problems(&file);
    assert!(found.iter().any(|problem| problem.starts_with("/instances/5/attributes/rows: ") && problem.contains("should be a list")), "{found:?}");
}

#[test]
fn where_codes_files_go_is_inherited_and_built_into_the_run() {
    use crabsim::CsvWrites::{Always, Never, PerRun};
    let mut file = welding();
    let mut attributes = file["instances"][TABLE]["attributes"].take();
    attributes["csv_writes"] = json!("never");
    attributes["csv_file"] = json!("times.csv");
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Shared times", "parent": "Table", "attributes": attributes }));
    file["instances"][TABLE]["class"] = json!("Shared times");
    file["instances"][TABLE]["attributes"] = json!({});
    file["classes"][3]["attributes"]["own_attributes"]["limits"]["csv_writes"] = json!("always");
    let csv = |file: &Value, name: &str| {
        let description = model(file).to_description();
        let table = description.tables().iter().find(|table| table.name == name).unwrap_or_else(|| panic!("no table {name}"));
        (table.csv.file.as_deref().map(str::to_string), table.csv.writes)
    };
    assert_eq!(csv(&file, "Cycle times"), (Some("times.csv".into()), Never));
    assert_eq!([csv(&file, "Limits"), csv(&file, "Weld 2.times"), csv(&file, "Weld 2.limits")], [(None, PerRun), (None, PerRun), (None, Always)]);
    // An instance with rows of its own has its class's setting, though not its file.
    file["instances"][TABLE]["attributes"] = json!({ "rows": [["Frame", "45s", "50s"], ["Door", "1s", "1s"]] });
    assert_eq!(csv(&file, "Cycle times"), (None, Never));
    file["instances"][TABLE]["attributes"]["csv_writes"] = json!("per_run");
    assert_eq!(csv(&file, "Cycle times"), (None, PerRun));
    let saved = saved(&file);
    assert_eq!((&saved["instances"][TABLE]["attributes"]["csv_writes"], &saved["classes"][3]["attributes"]["own_attributes"]["limits"]["csv_writes"]), (&json!("per_run"), &json!("always")));

    file["instances"][TABLE]["attributes"]["csv_writes"] = json!("sometimes");
    let found = one_problem(&file);
    assert!(found.starts_with("/instances/5/attributes/csv_writes: ") && found.contains("per_run") && found.contains("never"), "{found}");
    let mut file = welding();
    file["classes"][3]["attributes"]["own_attributes"]["shift"]["csv_writes"] = json!("never");
    assert_eq!(one_problem(&file), "/classes/3/attributes/own_attributes/shift/csv_writes: only a Table or a List has `csv_writes`, and this is an Int");
    let mut file = welding();
    file["instances"][2]["attributes"]["csv_writes"] = json!("never");
    assert!(one_problem(&file).starts_with("/instances/2/attributes/csv_writes: "));
}

mod in_code {
    use super::*;
    use crabsim::{CodeFiles, CsvWrites, FileFound, ModelFiles};
    use crabsim_guest::{hook, log, Object};
    use crabsim_model::crabsim_code::{native::NativeModule, Library as CodeLibrary, LogLine, Options};
    use std::sync::{Arc, Mutex};

    hook! {
        /// Reads new times and pauses, and writes both.
        fn reads(_call: Call, times: Object, pauses: Object) {
            let (times, pauses) = (times.table().unwrap(), pauses.table().unwrap().list());
            match times.read_csv(None).and_then(|()| pauses.read_csv("pauses.csv")) {
                Ok(()) => log!("{} rows, {} pauses", times.rows(), pauses.len()),
                Err(why) => log!("{why}"),
            }
            times.write_csv("left.csv").unwrap();
            pauses.write_csv(None).unwrap();
        }
    }

    /// Files with these texts.
    struct Files(&'static [(&'static str, &'static str)]);

    impl ModelFiles for Files {
        fn place(&self, name: &str) -> Result<Arc<str>, String> {
            Ok(name.into())
        }

        fn read(&self, file: &str) -> Result<Option<FileFound>, String> {
            Ok(self.0.iter().find(|(name, _)| *name == file).map(|(_, text)| FileFound { bytes: text.as_bytes().into(), modified: None }))
        }
    }

    /// A model's code reads and writes its tables' files in the form a user's have, by the names and
    /// words of the model, and says by its settings where they go.
    #[test]
    fn a_models_code_reads_and_writes_its_tables_files() {
        let mut file = with_table(json!({ "csv_file": "times.csv", "csv_writes": "always" }));
        file["instances"][TABLE + 1]["attributes"] = json!({ "value_type": "Time", "rows": ["11s"], "csv_file": "rests.csv" });
        file["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "files.reads", "with": { "times": "Cycle times", "pauses": "Limits" } } });
        let model = model(&file);
        for (files, says, written) in [
            (
                &[("times.csv", "Weld 1;Weld 2;Part\n47,5;1min;Frame\n20;;Door\n;2min;Big frame\n"), ("pauses.csv", "1.5\n2min\n")][..],
                "3 rows, 2 pauses",
                ["\u{feff}Part,Weld 1,Weld 2\r\nFrame,00:00:47.500,00:01:00\r\nDoor,00:00:20,\r\nBig frame,,00:02:00\r\n", "\u{feff}00:00:01.500\r\n00:02:00\r\n"],
            ),
            (
                &[("times.csv", "Part,Weld 1,Weld 2\nFrame,45s,\nDor,30s,\n")][..],
                "times.csv, line 3, column `Part`: there is no class `Dor`: did you mean `Door`?",
                ["\u{feff}Part,Weld 1,Weld 2\r\nFrame,00:00:45,00:00:50\r\nDoor,00:00:30,00:00:35\r\n", "\u{feff}00:00:11\r\n"],
            ),
        ] {
            let mut library = CodeLibrary::new();
            library.add_native(NativeModule::new("files").function(reads::SIGNATURE, reads)).unwrap();
            let lines = Arc::new(Mutex::new(Vec::new()));
            let sink = lines.clone();
            let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), ..Options::default() };
            let mut description = model.to_description_with_code(Arc::new(library), options).unwrap_or_else(|problems| panic!("{problems:#?}"));
            description.set_files(CodeFiles::new(Arc::new(Files(files))));
            let mut run = description.build(0);
            run.init().unwrap();
            run.advance_to(SimTime::from_secs(101)).unwrap();
            assert_eq!(lines.lock().unwrap()[0], says);
            let out = run.take_written_files();
            let out: Vec<_> = out.iter().map(|file| (&*file.file, &*file.text, file.writes)).collect();
            assert_eq!(out, [("left.csv", written[0], CsvWrites::Always), ("rests.csv", written[1], CsvWrites::PerRun)]);
        }
    }
}

// ---------- Libraries ----------

/// A project's folder of its own, gone with the value.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = std::env::temp_dir().join(format!("crabsim-tables-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    fn load(&self, file: &Value) -> Result<Model, Vec<String>> {
        load_with_libraries(&file.to_string(), &LibraryPlaces::new(&self.0)).map_err(|problems| problems.iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect())
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A library whose table class names a class of its own, and one that uses it.
fn robots() -> Value {
    json!({
        "format_version": 2, "name": "robots", "version": 1, "enums": { "Hand": ["left", "right"] },
        "classes": [
            { "name": "Gripper", "parent": "MU" },
            { "name": "Times", "parent": "Table", "attributes": {
                "columns": [{ "name": "Part", "type": "Class<Gripper>" }, { "class": "Gripper", "type": "Time" }, { "name": "Hand", "type": "Hand" }],
                "rows": [["Gripper", "3s", "left"]]
            } },
            { "name": "Cell", "parent": "Station", "attributes": { "own_attributes": { "times": { "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "Time", "type": "Time" }] } } } }
        ]
    })
}

#[test]
fn a_librarys_table_class_names_its_own_classes() {
    let folder = Folder::new("library");
    std::fs::create_dir_all(folder.0.join("libraries/robots/v1")).unwrap();
    folder.write("libraries/robots/v1/library.json", &robots().to_string());
    let mut file = welding();
    file["libraries"] = json!({ "robots": { "version": 1 } });
    file["instances"][1]["attributes"]["mu_class"] = json!("robots/Gripper");
    file["instances"][2]["attributes"]["process_time"]["table"] = json!("Times[mu.class, robots/Gripper]");
    file["instances"][2]["attributes"]["process_time"] = json!({ "rules": ["when class = robots/Gripper then Times[mu.class, mu.class]", "otherwise default"], "default": "5s" });
    file["instances"][3] = json!({ "name": "Weld 2", "class": "robots/Cell", "attributes": { "process_time": { "table": "this.times[Time, this]", "default": "5s" }, "times": [["Weld 2", "8s"]] } });
    file["instances"][TABLE] = json!({ "name": "Times", "class": "robots/Times" });
    let model = folder.load(&file).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let (words, ended) = decided(&model, 400);
    assert_eq!(ended, Ok(()));
    let of = |station: &str| words.iter().find(|words| words.object == station && words.class == "robots/Gripper").map(time_of).unwrap();
    assert_eq!((of("Weld 1").as_str(), of("Weld 2").as_str()), ("00:00:03", "00:00:08"));
    // A library's attribute says nothing of itself in the file, and a rename has to know it.
    let mut text: Value = serde_json::from_str(&model.save()).unwrap();
    crabsim_model::rename_in_file_with(&mut text, Renamed::Instance, "Weld 2", "Robot", &model.library_names());
    assert_eq!(text["instances"][3]["attributes"]["times"][0][0], "Robot");
}

#[test]
fn a_librarys_table_is_checked_as_a_models_is() {
    let problems = |change: &dyn Fn(&mut Value)| {
        let mut file = robots();
        change(&mut file);
        load_library(&file.to_string()).err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect::<Vec<_>>()
    };
    assert_eq!(problems(&|_| ()), Vec::<String>::new());
    let text = load_library(&robots().to_string()).unwrap().save();
    assert_eq!(load_library(&text).unwrap().save(), text);
    let found = problems(&|file| file["classes"][1]["attributes"]["rows"][0][1] = json!("soon"));
    assert!(found[0].starts_with("/classes/1/attributes/rows/0/1: \"soon\" is not a Time"), "{found:#?}");
    let found = problems(&|file| file["classes"][1]["attributes"]["columns"][1] = json!({ "object": "Weld 1", "type": "Time" }));
    assert!(found[0].starts_with("/classes/1/attributes/columns/1/object: "), "{found:#?}");
    let found = problems(&|file| file["classes"][1]["attributes"]["rows"] = json!({ "file": "times.csv" }));
    assert!(found[0].starts_with("/classes/1/attributes/rows"), "{found:#?}");
}

// ---------- Found by name ----------

#[test]
fn a_table_is_found_by_its_name_and_its_cells_by_heading_entry_or_place() {
    let mut file = welding();
    let attributes = &mut file["instances"][TABLE]["attributes"];
    attributes["columns"].as_array_mut().unwrap().push(json!({ "name": "Plan", "type": "Table", "columns": [{ "name": "Step", "type": "Int" }, { "name": "Time", "type": "Time" }] }));
    for (row, plan) in [json!([[10, "1s"], [20, "2s"]]), Value::Null].into_iter().enumerate() {
        attributes["rows"][row].as_array_mut().unwrap().push(plan);
    }
    file["instances"][3]["attributes"]["times"] = json!([["Door", "9s"]]);
    let model = model(&file);
    let table = model.open_table("Cycle times").unwrap();
    assert_eq!((table.instance, table.owner.as_str(), table.attribute.as_str(), table.rows.len()), (true, "Cycle times", "rows", 2));
    assert_eq!((table.column("Weld 2"), table.column("#2")), (Ok(2), Ok(1)));
    assert_eq!((table.row(&json!("Door")), table.row(&json!("#1"))), (Ok(1), Ok(0)));
    assert!(table.column("Weld 3").unwrap_err().contains("did you mean `Weld"));
    assert!(table.column("#9").unwrap_err().contains("it has 4"));
    assert!(table.row(&json!("Lid")).unwrap_err().contains("no row has `Lid` in the row index `Part`"));
    assert!(table.row(&json!("2")).unwrap_err().contains("the row at place 2 is `#2`"));
    assert!(table.row(&json!("#0")).unwrap_err().contains("counted from 1"));

    // In a cell, whose entries are numbers, written as one or as text.
    let plan = model.open_table("Cycle times[Plan, Frame]").unwrap();
    assert_eq!((plan.within.as_slice(), plan.owner.as_str()), (&[(0, Some(3))][..], "Cycle times"));
    assert_eq!((plan.row(&json!(20)), plan.row(&json!("20"))), (Ok(1), Ok(1)));
    assert_eq!(model.open_table("Cycle times[Plan, Door]").unwrap().rows.len(), 0, "an empty cell is an empty table");
    assert!(model.open_table("Cycle times[Weld 1, Door]").unwrap_err().contains("of type Time"));

    // In an attribute of the user's own, an instance's and its class's, and lists.
    let own = model.open_table("Weld 2.times").unwrap();
    assert_eq!((own.owner.as_str(), own.attribute.as_str(), own.rows.len(), own.origin), ("Weld 2", "times", 1, crabsim_model::Origin::Instance));
    assert_eq!(model.open_table("Welder.times").unwrap().rows.len(), 2);
    let list = model.open_table("Limits").unwrap();
    assert!(list.is_list() && list.row(&json!("#2")) == Ok(1) && list.row(&json!("11s")).unwrap_err().contains("by place"));
    for (name, why) in [("Weld 1", "`Weld 1` is of class Station"), ("Weld 2.shift", "is of type Int"), ("Cycle time", "did you mean `Cycle times`"), ("Weld 2.tims", "did you mean `Weld 2.times`"), ("Cycle times[Weld 3, Frame]", "did you mean `Weld 1`"), ("Cycle times[Weld 1, Dor]", "did you mean `Door`"), ("Limits[a, #1]", "by place alone")] {
        let said = model.open_table(name).unwrap_err();
        assert!(said.contains(why), "{name}: {said}");
    }
}

#[test]
fn every_cell_of_the_wrong_type_is_found() {
    let rows: Vec<Value> = (0..30).map(|row| json!(["Frame", row, "soon"])).collect();
    let model = model(&welding());
    let table = model.open_table("Cycle times").unwrap();
    let given = model.wrong_types(Attribute::Rows, "Table", &json!(rows));
    assert!(given.is_empty(), "the columns say what a cell is: {given:?}");
    let wrong = model.wrong_own_value("times", &json!([["Frame", "soon"], ["Door", "2s"], ["Door", true]]));
    assert_eq!(wrong.iter().map(|(pointer, _)| pointer.as_str()).collect::<Vec<_>>(), ["/0/1", "/2/1"]);
    let typed = with_table(json!({ "rows": rows }));
    let (read, _) = crabsim_model::load_what_can_be_read(&typed.to_string());
    assert_eq!(read.wrong_cells(&read.open_table("Cycle times").unwrap().rows, &table.columns).len(), 30);
}
