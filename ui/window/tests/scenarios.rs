//! A scenario's changed values as the window's table shows and changes them (ADR 0044, spec issue
//! 403): its lines and columns, what a cell says, what is typed in one, and which rows of the file
//! come of it. No window.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::{ChangedValue, Model};
use crabsim_window::scenario_table::{Change, Go, LineOf, Named, Nesting, Shows, Table, To};
use crabsim_window::scenarios::{row_json, typed_time, Facts, ScenarioEdit, What};
use crabsim_window::workspace::Workspace;
use serde_json::json;

/// A Source, three Stations of a class with 97% availability, one of them with a comma in its
/// name, one with two failure profiles, a Conveyor and a Drain called as its class.
const LINE: &str = r#"{"format_version":4,
  "classes":[{"name":"Production station","parent":"Station","attributes":{"process_time":"45","failures":[{"name":"Fault","availability":0.97,"repair_time":{"erlang":{"mean":"300","k":2}}}]}}],
  "instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"60"}},
  {"name":"M04","class":"Production station","position":{"x":3,"y":0}},
  {"name":"M05","class":"Production station","position":{"x":6,"y":0}},
  {"name":"Press, left","class":"Production station","position":{"x":9,"y":0},"attributes":{"process_time":"50"}},
  {"name":"Oven","class":"Station","position":{"x":12,"y":0},"attributes":{"process_time":"30","failures":[{"name":"Motor","availability":0.90,"repair_time":{"erlang":{"mean":"300","k":2}}},{"name":"Door","availability":0.99,"repair_time":{"erlang":{"mean":"60","k":2}}}]}},
  {"name":"Belt","class":"Conveyor","position":{"x":16,"y":0},"attributes":{"dimensions":{"length":4,"width":1,"height":1},"speed":0.5}},
  {"name":"Drain","class":"Drain","position":{"x":20,"y":0}}],
  "connections":[
  {"from":"In","to":"M04","exit":1,"entrance":1},{"from":"M04","to":"M05","exit":1,"entrance":1},{"from":"M05","to":"Press, left","exit":1,"entrance":1},
  {"from":"Press, left","to":"Oven","exit":1,"entrance":1},{"from":"Oven","to":"Belt","exit":1,"entrance":1},{"from":"Belt","to":"Drain","exit":1,"entrance":1}],
  "scenarios":[{"name":"A bad month","length":"20d","warm_up":"1d","observations":20,"changes":[
    {"classes":["Production station"],"except":{"objects":["M05"]},"attribute":"availability","value":"94%"},
    {"objects":["Belt"],"attribute":"speed","value":"-10%"}]}]}"#;

fn model() -> Model {
    crabsim_model::load(LINE).unwrap_or_else(|problems| panic!("{problems:?}"))
}

fn facts() -> Facts {
    Facts::new(&model(), Some("a hash"))
}

fn object(name: &str) -> Named {
    Named::Object(name.to_string())
}

fn class(name: &str) -> Named {
    Named::Class(name.to_string())
}

/// What a scenario can change, by its label.
fn what(label: &str) -> What {
    let facts = facts();
    let whats = facts.whats(&[Named::All]);
    whats.iter().find(|what| what.label() == label).cloned().unwrap_or_else(|| panic!("no {label} in {:?}", whats.iter().map(What::label).collect::<Vec<_>>()))
}

/// The model with these rows in its scenario, given as they stand in a file.
fn with_rows(rows: &str) -> Model {
    let mut file: serde_json::Value = serde_json::from_str(LINE).unwrap();
    file["scenarios"][0]["changes"] = serde_json::from_str(rows).unwrap();
    crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:?}"))
}

/// Setting cells to a value as it is typed.
fn set(lines: &[Named], label: &str, typed: &str) -> Change {
    let what = what(label);
    let to = To::Value(facts().read(&what, typed).unwrap());
    Change::Set { lines: lines.to_vec(), what, to }
}

/// Rows as they stand in a file.
fn written(rows: &[ChangedValue]) -> Vec<String> {
    rows.iter().map(|row| row_json(row).to_string()).collect()
}

/// The scenario's rows after a change, as they stand in the file.
fn after(model: &Model, change: &Change) -> Vec<serde_json::Value> {
    change.on(model, "A bad month").unwrap_or_else(|why| panic!("{why}")).iter().map(row_json).collect()
}

/// A scenario's table, worked out.
struct Seen {
    model: Model,
    facts: Facts,
    table: Table,
}

impl Seen {
    fn of(model: Model) -> Seen {
        let facts = Facts::worked_out(&model, Some("a hash"));
        let mut seen = Seen { model, facts, table: Table::default() };
        seen.follow();
        seen
    }

    fn follow(&mut self) {
        assert!(self.table.follow(&self.model.scenarios[0], &self.facts));
    }

    /// The change is saved, and the table worked out from the new file.
    fn save(&mut self, change: &Change) {
        self.model.scenarios[0].changes = change.on(&self.model, "A bad month").unwrap_or_else(|why| panic!("{why}"));
        self.table.came(change, None);
        self.facts = Facts::worked_out(&self.model, Some(&format!("{:?}", self.model.scenarios[0].changes)));
        self.follow();
    }

    fn cell(&mut self, line: &Named, label: &str) -> Shows {
        self.follow();
        let line = self.table.place(line).unwrap_or_else(|| panic!("no line {line:?} in {:?}", self.table.lines()));
        let column = self.table.columns().iter().position(|what| what.label() == label).unwrap_or_else(|| panic!("no column {label}"));
        (*self.table.cell("A bad month", &self.facts, line, column)).clone()
    }

    /// Each line by its name, set in as it stands.
    fn lines(&mut self) -> Vec<String> {
        self.follow();
        let words = |of: &LineOf| match of {
            LineOf::Named(named) => named.text().to_string(),
            LineOf::Others { count, .. } => format!("+{count}"),
            LineOf::Fewer(_) => "fewer".to_string(),
        };
        self.table.lines().iter().map(|line| format!("{}{}", "  ".repeat(line.depth), words(&line.of))).collect()
    }

    /// What a scenario of this model can change, by its label.
    fn what(&self, label: &str) -> What {
        self.facts.whats(&[Named::All]).into_iter().find(|what| what.label() == label).unwrap_or_else(|| panic!("no {label}"))
    }

    /// Types in a cell and enters it.
    fn enter(&mut self, line: &Named, label: &str, typed: &str) -> Option<Change> {
        self.follow();
        let what = self.what(label);
        self.table.go_to(line.clone(), Some(what), false, false);
        self.type_in(typed)
    }

    fn type_in(&mut self, typed: &str) -> Option<Change> {
        self.table.begin("A bad month", &self.facts, true);
        self.table.typing.as_mut().expect("a cell to type in").text = typed.to_string();
        self.table.enter("A bad month", &self.facts, None)
    }

    /// Takes an entry of a cell's list by what it shows.
    fn pick(&mut self, line: &Named, label: &str, shown: &str) -> Option<Change> {
        self.follow();
        let what = self.what(label);
        self.table.go_to(line.clone(), Some(what), false, false);
        self.table.begin("A bad month", &self.facts, false);
        let offered = self.table.typing.as_ref().expect("a cell to type in").offered.clone();
        let entry = offered.iter().find(|entry| entry.name == shown).unwrap_or_else(|| panic!("no {shown} in {offered:?}"));
        self.table.enter("A bad month", &self.facts, Some(entry))
    }
}

fn changed(shows: &Shows) -> (&str, &str) {
    (&shows.changed, &shows.holds)
}

#[test]
fn a_scenarios_settings_read_as_fields_and_back() {
    let settings = ScenarioEdit::of(&model().scenarios[0], true);
    assert_eq!((settings.length.as_str(), settings.warm_up.as_str(), settings.observations.as_str()), ("20d", "1d", "20"));
    assert_eq!(settings.checked().unwrap(), json!({ "length": "20d", "warm_up": "1d", "observations": 20 }), "whether it runs by itself is said only once changed");
    assert_eq!(typed_time(crabsim::time::parse_time("1:30:00").unwrap()), "90min");
}

/// The drawing of spec 403: the class, under it an exception and an object with a value of its own.
#[test]
fn the_table_shows_what_is_changed_and_what_holds_anyway() {
    let mut seen = Seen::of(with_rows(
        r#"[{"classes":["Production station"],"except":{"objects":["M05"]},"attribute":"availability","value":"94%"},
            {"objects":["M04"],"attribute":"breakdowns","value":"off"},
            {"classes":["Conveyor"],"attribute":"speed","value":"-10%"}]"#,
    ));
    assert_eq!(seen.lines(), ["Production station", "  M04", "  M05", "  +1", "Conveyor"]);
    assert_eq!(seen.table.columns().iter().map(What::label).collect::<Vec<_>>(), ["breakdowns", "availability", "speed"]);
    let of = class("Production station");
    assert_eq!(changed(&seen.cell(&of, "availability")), ("94%", ""));
    assert_eq!(changed(&seen.cell(&of, "breakdowns")), ("", "on"));
    assert!(seen.cell(&of, "speed").shut.unwrap().contains("has no speed"));
    assert_eq!(changed(&seen.cell(&object("M05"), "availability")), ("", "97%, as in the model"));
    assert_eq!(changed(&seen.cell(&object("M05"), "breakdowns")), ("", "on"));
    assert_eq!(changed(&seen.cell(&object("M04"), "breakdowns")), ("off", ""));
    assert_eq!(changed(&seen.cell(&class("Conveyor"), "speed")), ("-10%", "0.45"), "what comes of a value in percent");
    assert_eq!(seen.cell(&class("Conveyor"), "speed").in_model, "0.5");
}

#[test]
fn classes_unfold_to_those_that_differ_or_to_every_object() {
    let mut seen = Seen::of(model());
    assert_eq!(seen.lines(), ["Production station", "  M05", "  +2", "Conveyor", "  Belt"], "an object stands under its class");
    let of = class("Production station");
    seen.table.fold(&of);
    assert_eq!(seen.lines(), ["Production station", "Conveyor", "  Belt"]);
    seen.table.fold(&of);
    seen.table.show_all(&of, true);
    assert_eq!(seen.lines(), ["Production station", "  M04", "  M05", "  Press, left", "  fewer", "Conveyor", "  Belt"]);
    assert_eq!(changed(&seen.cell(&object("M04"), "availability")), ("", "94%"));
    seen.table.show_all(&of, false);
    seen.table.add_lines([object("Oven")]);
    assert_eq!(seen.lines(), ["Station", "  Production station", "    M05", "    +2", "  Oven", "Conveyor", "  Belt"], "and that under a wider one with a line");
}

#[test]
fn what_is_typed_in_a_cell_becomes_rows_of_the_file() {
    let mut seen = Seen::of(model());
    // An object's own value, and its class's changed afterwards.
    let change = seen.enter(&object("M05"), "availability", "90").unwrap();
    let waiting = seen.cell(&object("M05"), "availability");
    assert_eq!((changed(&waiting), waiting.saving), (("90%", ""), true), "it shows at once");
    seen.save(&change);
    let change = seen.enter(&class("Production station"), "availability", "95%").unwrap();
    seen.save(&change);
    assert_eq!(changed(&seen.cell(&object("M05"), "availability")), ("90%", ""), "the object's own counts over its class's");
    let rows: Vec<_> = seen.model.scenarios[0].changes.iter().map(row_json).collect();
    assert_eq!(rows[0]["value"], "95%");
    assert!(rows.iter().any(|row| (&row["objects"], &row["value"]) == (&json!(["M05"]), &json!("90%"))), "{rows:?}");
    // Back to what the model has, then to what its class says.
    let change = seen.pick(&object("M05"), "availability", "as in the model").unwrap();
    seen.save(&change);
    assert_eq!(changed(&seen.cell(&object("M05"), "availability")), ("", "97%, as in the model"));
    let change = seen.pick(&object("M05"), "availability", "as Production station").unwrap();
    seen.save(&change);
    assert_eq!(changed(&seen.cell(&object("M05"), "availability")), ("", "95%"), "its line stays until it is taken out");
    // A row that would change nothing isn't one.
    assert_eq!(seen.enter(&class("Production station"), "availability", "95%"), None);
    // A class's exception is still there when the class gets another value.
    let model = model();
    let rows = after(&model, &set(&[class("Production station")], "availability", "93%"));
    assert_eq!((&rows[0]["value"], &rows[0]["except"]), (&json!("93%"), &json!({ "objects": ["M05"], "classes": [] })));
}

#[test]
fn one_value_is_typed_for_every_line_chosen() {
    let mut seen = Seen::of(model());
    seen.table.add_lines([object("M04"), object("Oven"), object("Belt")]);
    seen.follow();
    seen.table.go_to_a_value(&seen.facts);
    assert_eq!(seen.table.at.as_ref().and_then(|at| at.what.clone()), Some(what("availability")), "the first it has");
    seen.table.add_column(what("process_time"));
    seen.follow();
    assert_eq!(seen.table.chosen().len(), 3);
    let change = seen.type_in("+10%").unwrap();
    seen.save(&change);
    let row = row_json(seen.model.scenarios[0].changes.last().unwrap());
    assert_eq!((&row["objects"], &row["value"]), (&json!(["M04", "Oven"]), &json!("+10%")), "one row, without the conveyor, which has no process time");
    // Emptied together, the row goes.
    seen.table.go_to(object("M04"), Some(what("process_time")), false, false);
    seen.table.go_to(object("Oven"), Some(what("process_time")), true, false);
    let change = seen.table.clear("A bad month", &seen.facts).unwrap();
    seen.save(&change);
    assert_eq!(seen.model.scenarios[0].changes.len(), 2);
}

#[test]
fn the_keyboard_goes_through_the_cells() {
    let mut seen = Seen::of(model());
    seen.table.go(Go::Down, false);
    let at = |seen: &Seen| (seen.table.at.as_ref().unwrap().line.text().to_string(), seen.table.at.as_ref().unwrap().what.as_ref().map(What::label));
    assert_eq!(at(&seen), ("Production station".to_string(), Some("availability".to_string())), "the first cell");
    for (go, line, column) in [(Go::Down, "M05", Some("availability")), (Go::Down, "Conveyor", Some("availability")), (Go::Right, "Conveyor", Some("speed")), (Go::Bottom, "Belt", Some("speed")), (Go::Left, "Belt", Some("availability")), (Go::Left, "Belt", None), (Go::Top, "Production station", None)] {
        seen.table.go(go, false);
        assert_eq!(at(&seen), (line.to_string(), column.map(str::to_string)));
    }
    seen.table.go(Go::Down, true);
    seen.table.go(Go::Down, true);
    assert_eq!(seen.table.chosen(), [class("Production station"), object("M05"), class("Conveyor")]);
}

#[test]
fn a_line_and_a_column_are_taken_out_with_all_they_change() {
    let mut seen = Seen::of(model());
    let change = seen.table.take_line("A bad month", &seen.facts, &object("M05")).unwrap();
    seen.save(&change);
    assert_eq!(row_json(&seen.model.scenarios[0].changes[0]).get("except"), None, "its exception too");
    assert_eq!(seen.lines(), ["Production station", "Conveyor", "  Belt"]);
    let change = seen.table.take_column("A bad month", &seen.facts, &what("speed")).unwrap();
    seen.save(&change);
    assert_eq!(seen.lines(), ["Production station"]);
    // One added by hand with nothing in it needs no change of the file.
    seen.table.add_lines([object("Oven")]);
    seen.follow();
    assert_eq!(seen.table.take_line("A bad month", &seen.facts, &object("Oven")), None);
    assert_eq!(seen.lines(), ["Production station"]);
}

#[test]
fn only_what_the_objects_have_can_be_changed() {
    let facts = facts();
    let labels = |named: Named| facts.whats(&[named]).iter().map(What::label).collect::<Vec<_>>();
    let belt = labels(object("Belt"));
    assert!(belt.contains(&"speed".to_string()) && !belt.contains(&"process_time".to_string()) && !belt.contains(&"breakdowns".to_string()), "{belt:?}");
    let oven = labels(object("Oven"));
    assert!(oven.contains(&"availability of Motor".to_string()) && oven.contains(&"availability".to_string()), "{oven:?}");
    assert!(!labels(object("M04")).iter().any(|label| label.contains(" of Fault")), "one profile needs no name");
    // A cell of a line without it isn't typed in.
    let mut seen = Seen::of(model());
    seen.table.go_to(object("Belt"), Some(what("availability")), false, false);
    seen.table.begin("A bad month", &seen.facts, false);
    assert!(seen.table.typing.is_none() && seen.table.refused.as_ref().unwrap().contains("Belt has no availability"));
}

#[test]
fn what_can_be_named_is_offered_with_all_objects_and_classes_first() {
    let facts = facts();
    let names: Vec<String> = facts.offered().iter().map(|entry| entry.name.clone()).collect();
    assert_eq!(names[0], "all objects");
    let of: Vec<Named> = facts.offered().iter().map(|entry| Facts::named(&entry.value)).collect();
    assert_eq!(of[0], Named::All);
    // The Drain is an object and a class.
    assert!(of.contains(&class("Drain")) && of.contains(&object("Drain")));
    assert!(of.iter().position(|named| *named == class("Drain")) < of.iter().position(|named| *named == object("In")));
}

#[test]
fn a_value_is_typed_as_a_person_writes_it() {
    let value = |label: &str, named: &str, typed: &str| after(&model(), &set(&[object(named)], label, typed)).into_iter().find(|row| row["objects"] == json!([named])).unwrap()["value"].clone();
    assert_eq!(value("availability", "M04", "94.5%"), json!("94.5%"));
    assert_eq!(value("availability", "M04", "93"), json!("93%"), "the sign left out");
    assert_eq!(value("speed", "Belt", "-20%"), json!("-20%"));
    assert_eq!(value("speed", "Belt", "0.4"), json!(0.4));
    assert!(facts().read(&what("process_time"), "45s").is_ok() && facts().read(&what("process_time"), "45").is_ok());
    let mut seen = Seen::of(model());
    seen.table.add_lines([object("M04")]);
    seen.table.add_column(what("process_time"));
    assert_eq!(seen.enter(&object("M04"), "process_time", "quick"), None);
    assert!(seen.table.typing.as_ref().unwrap().wrong.is_some(), "the field stays, with why");
    // Breakdowns are only turned off, from a list.
    seen.table.add_column(what("breakdowns"));
    assert_eq!(seen.enter(&object("M04"), "breakdowns", "on"), None);
    assert!(seen.table.typing.as_ref().unwrap().wrong.as_ref().unwrap().contains("Choose one"));
    let change = seen.pick(&object("M04"), "breakdowns", "off").unwrap();
    seen.save(&change);
    assert_eq!(changed(&seen.cell(&object("M04"), "breakdowns")), ("off", ""));
}

#[test]
fn a_source_and_a_station_are_given_other_objects_from_a_list() {
    let mut seen = Seen::of(model());
    seen.table.add_lines([object("M04")]);
    seen.table.add_column(what("detour"));
    let change = seen.pick(&object("M04"), "detour", "Oven").unwrap();
    seen.save(&change);
    let shown = seen.cell(&object("M04"), "detour");
    assert_eq!((changed(&shown), shown.in_model.as_str()), (("Oven", ""), "none"));
    // Typed whole, it has to be one of the list.
    assert_eq!(seen.enter(&object("M04"), "detour", "Ofen"), None);
    assert!(seen.table.typing.is_some());
}

#[test]
fn two_values_of_one_name_show_in_one_cell_until_another_is_typed() {
    let mut seen = Seen::of(with_rows(r#"[{"objects":["M04"],"attribute":"process_time","value":"50s"},{"objects":["M04"],"attribute":"process_time","value":"-10%"}]"#));
    assert_eq!(changed(&seen.cell(&object("M04"), "process_time")), ("50s, then -10%", "45s"));
    let change = seen.enter(&object("M04"), "process_time", "40s").unwrap();
    seen.save(&change);
    assert_eq!(seen.model.scenarios[0].changes.len(), 1);
    assert_eq!(changed(&seen.cell(&object("M04"), "process_time")), ("40s", ""));
}

/// A class's row below that of one of its objects: the table shows what holds, and changing it
/// writes classes first with the same effect.
#[test]
fn rows_whose_order_cant_be_shown_are_written_again_classes_first() {
    let mut seen = Seen::of(with_rows(r#"[{"objects":["M04"],"attribute":"process_time","value":"50s"},{"classes":["Production station"],"attribute":"process_time","value":"40s"}]"#));
    assert_eq!(changed(&seen.cell(&class("Production station"), "process_time")), ("40s", ""));
    seen.table.add_lines([object("Press, left")]);
    let change = seen.enter(&object("Press, left"), "process_time", "42s").unwrap();
    let before = process_times(&seen.model);
    seen.save(&change);
    let now = process_times(&seen.model);
    assert_eq!((now[0], now[1], now[2]), (before[0], before[1], 42.0));
}

/// The process time in the scenario of M04, M05, `Press, left` and the Oven, in seconds.
fn process_times(model: &Model) -> Vec<f64> {
    let run = model.in_scenario("A bad month").unwrap().unwrap_or_else(|problems| panic!("{problems:?}"));
    (1..5).map(|place| run.model.resolve(place).unwrap().attributes.process_time.unwrap().as_secs_f64()).collect()
}

#[test]
fn a_change_that_brings_a_problem_is_refused_with_why() {
    let model = model();
    let change = set(&[object("M04")], "process_time", "45s");
    assert!(change.on(&model, "A quiet month").unwrap_err().contains("no scenario"));
    let orders = Change::Set { lines: vec![object("M04")], what: what("detour"), to: To::Value(facts().read(&what("detour"), "Ofen").unwrap()) };
    let why = orders.on(&model, "A bad month").unwrap_err();
    assert!(why.contains("Ofen"), "{why}");
    // A problem that is there already doesn't keep the rest from being changed.
    let broken = with_rows(r#"[{"objects":["M99"],"attribute":"process_time","value":"45s"}]"#);
    let rows = after(&broken, &change);
    assert!(rows.iter().any(|row| row["objects"].as_array().unwrap().contains(&json!("M04"))), "{rows:?}");
    let mut seen = Seen::of(broken);
    let shown = seen.cell(&object("M99"), "process_time");
    assert_eq!(shown.said.map(|(_, problem)| problem), Some(true));
    assert!(seen.table.lines().iter().any(|line| line.missing));
    let (said, _) = seen.table.said("A bad month", &seen.facts);
    assert!(said[0].problem && said[0].words.contains("M99"), "{said:?}");
    // Its value goes back to what it was, with why.
    let mut seen = Seen::of(model);
    let change = seen.enter(&object("Belt"), "speed", "-20%").unwrap();
    seen.table.came(&change, Some("The file was changed outside".to_string()));
    assert_eq!(seen.cell(&object("Belt"), "speed").changed, "-10%");
    assert!(seen.table.refused.is_some());
}

/// What the table says holds: from the widest line to the narrowest, what the model has where the line
/// is as in the model, and on it the line's value, or its share of what holds by then.
#[test]
fn any_order_of_changes_gives_what_the_lines_say() {
    let base = crabsim_model::load(
        r#"{"format_version":4,"classes":[
          {"name":"Machine","parent":"Station","attributes":{"process_time":"100"}},{"name":"Fast","parent":"Machine","attributes":{"process_time":"60"}},{"name":"Slow","parent":"Machine"}],
          "instances":[{"name":"F1","class":"Fast","position":{"x":0,"y":0}},{"name":"F2","class":"Fast","position":{"x":3,"y":0}},{"name":"S1","class":"Slow","position":{"x":6,"y":0}},
          {"name":"M1","class":"Machine","position":{"x":9,"y":0},"attributes":{"process_time":"80"}},{"name":"T1","class":"Station","position":{"x":12,"y":0},"attributes":{"process_time":"20"}}],
          "connections":[],"scenarios":[{"name":"A bad month","length":"1d"}]}"#,
    )
    .unwrap_or_else(|problems| panic!("{problems:?}"));
    let nesting = Nesting::of(&base);
    let (facts, process_time) = (facts(), what("process_time"));
    let names: Vec<Named> = [Named::All].into_iter().chain(["Station", "Machine", "Fast", "Slow"].map(class)).chain(["F1", "F2", "S1", "M1", "T1"].map(object)).collect();
    let mut seed = 7_u64;
    let mut any = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let in_model = [60.0, 60.0, 100.0, 80.0, 20.0];
    for _ in 0..150 {
        // Whether each line is as in the model, and its value.
        let mut cells: std::collections::HashMap<Named, (bool, Option<(f64, bool)>)> = Default::default();
        let mut rows: Vec<ChangedValue> = Vec::new();
        for _ in 0..12 {
            let mut lines: Vec<Named> = (0..1 + any(3)).map(|_| names[any(names.len())].clone()).collect();
            lines.dedup();
            let typed = [None, Some("model"), Some("-10%"), Some("+50%"), Some("30s"), Some("70s")][any(6)];
            let to = match typed {
                None => To::Nothing,
                Some("model") => To::Model,
                Some(typed) => To::Value(facts.read(&process_time, typed).unwrap()),
            };
            let mut now = base.clone();
            now.scenarios[0].changes = rows.clone();
            let change = Change::Set { lines: lines.clone(), what: process_time.clone(), to: to.clone() };
            match change.on(&now, "A bad month") {
                Ok(made) => assert_eq!(made, change.made(&rows, &nesting)),
                // A class with every object left out changes nothing, which the model has no row for.
                Err(why) => {
                    assert!(why.contains("none of its objects"), "{why}");
                    continue;
                }
            }
            rows = change.made(&rows, &nesting);
            for line in &lines {
                match typed {
                    None => drop(cells.remove(line)),
                    Some("model") => drop(cells.insert(line.clone(), (true, None))),
                    Some(typed) => {
                        let said = match typed.strip_suffix('%') {
                            Some(share) => (1.0 + share.parse::<f64>().unwrap() / 100.0, true),
                            None => (crabsim::time::parse_time(typed).unwrap().as_secs_f64(), false),
                        };
                        cells.entry(line.clone()).or_default().1 = Some(said);
                    }
                }
            }
            // The file has no words for "as in the model" where nothing wider is changed.
            let changed: Vec<Named> = cells.iter().filter(|(_, (_, value))| value.is_some()).map(|(named, _)| named.clone()).collect();
            cells.iter_mut().for_each(|(named, cell)| cell.0 &= changed.iter().any(|wider| wider != named && nesting.is_within(named, wider)));
            now.scenarios[0].changes = rows.clone();
            let run = now.in_scenario("A bad month").unwrap().unwrap_or_else(|problems| panic!("{problems:?}"));
            for (place, &its_own) in in_model.iter().enumerate() {
                let its = object(&base.instances[place].name);
                let over: Vec<Named> = [its.clone()].into_iter().chain(nesting.classes(&its).iter().map(|name| class(name))).chain([Named::All]).collect();
                let expected = over.iter().rev().fold(its_own, |holds, line| {
                    let (as_model, value) = cells.get(line).copied().unwrap_or_default();
                    let holds = if as_model { its_own } else { holds };
                    value.map_or(holds, |(value, share)| if share { holds * value } else { value })
                });
                let has = run.model.resolve(place).unwrap().attributes.process_time.unwrap().as_secs_f64();
                assert!((has - expected).abs() < 1e-3, "{its:?} has {has}, not {expected}, after {lines:?} to {to:?}: {:#?}", written(&rows));
            }
            // Written so, the table reads the same.
            assert!(now.classes_first(&rows).is_some());
        }
    }
}

#[test]
fn a_change_is_saved_through_the_catalogue_and_undone() {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-scenario-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    Catalogue::open(for_tests::settings(&folder, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.change_scenario_table("A bad month", &set(&[class("Production station")], "availability", "90%"), false).unwrap();
    workspace.check();
    workspace.change_scenario_table("A bad month", &set(&[object("M04"), object("Oven")], "breakdowns", "off"), false).unwrap();
    workspace.check();
    let rows = &workspace.latest().scenarios[0].changes;
    assert_eq!((rows.len(), row_json(&rows[0])["value"].as_str()), (3, Some("90%")));
    assert_eq!(workspace.status().unwrap().scenarios[0].problems, Vec::<String>::new());
    workspace.undo(2, false).unwrap();
    workspace.check();
    assert_eq!(workspace.latest().scenarios[0].changes, model().scenarios[0].changes);
    // One naming nothing keeps the scenario from running, and Validate lists it.
    let nothing = with_rows(r#"[{"objects":["M99"],"attribute":"process_time","value":"45s"}]"#).scenarios[0].changes.clone();
    workspace.set_scenario_rows("A bad month", &nothing, false).unwrap();
    workspace.check();
    let status = workspace.status().unwrap();
    assert!(status.scenarios[0].problems[0].contains("M99"), "{status:#?}");
    assert_eq!(status.scenarios[0].verdict_text().0, "can't run");
    let issues = workspace.validate().unwrap();
    let issue = issues.iter().find(|issue| issue.scenario.is_some()).unwrap_or_else(|| panic!("{issues:#?}"));
    assert_eq!((issue.scenario.as_deref(), issue.warning), (Some("A bad month"), false));
    drop(workspace);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The window works its facts out away from the drawing thread, so for a moment after a change it
/// has those of the version before: what was typed keeps showing, never what the cell had.
#[test]
fn facts_older_than_the_model_never_show_the_old_value_again() {
    let mut seen = Seen::of(model());
    let belt = object("Belt");
    let change = seen.enter(&belt, "speed", "-20%").unwrap();
    assert_eq!(seen.cell(&belt, "speed").changed, "-20%");
    seen.table.came(&change, None);
    seen.model.scenarios[0].changes = change.on(&seen.model, "A bad month").unwrap();
    seen.facts.outdated = true;
    assert_eq!(seen.cell(&belt, "speed").changed, "-20%", "saved, and not read yet");
    // A second one typed meanwhile.
    let second = seen.enter(&class("Conveyor"), "speed", "0.7").unwrap();
    seen.facts = Facts::worked_out(&seen.model, Some("another hash"));
    assert_eq!(changed(&seen.cell(&belt, "speed")), ("-20%", "0.4"));
    assert_eq!(seen.cell(&class("Conveyor"), "speed").changed, "0.7");
    seen.save(&second);
    assert_eq!(changed(&seen.cell(&belt, "speed")), ("-20%", "0.56"));
}

/// The line with an MU class, and with attributes of the user's own of every type on its Stations.
fn with_own(changes: serde_json::Value) -> Model {
    let mut file: serde_json::Value = serde_json::from_str(LINE).unwrap();
    file["format_version"] = json!(5);
    file["enums"] = json!({ "Colour": ["red", "green"] });
    let classes = file["classes"].as_array_mut().unwrap();
    classes[0]["attributes"]["own_attributes"] = json!({
        "tool_wear": { "type": "Share", "default": "5%" }, "checked": { "type": "Bool", "default": true }, "spare": { "type": "Object" }, "runs": { "type": "Int" },
        "set_up": { "type": "Time", "default": "45s" }, "reach": { "type": "Length", "default": 2 }, "factor": { "type": "Float", "default": 1.5 }, "paint": { "type": "Colour" },
        "note": { "type": "String" }, "next_belt": { "type": "Object<Conveyor>" }, "plan": { "type": "List<Time>", "default": ["1min"] }
    });
    classes.push(json!({ "name": "Door", "parent": "MU" }));
    file["instances"][2]["attributes"] = json!({ "tool_wear": "20%" });
    file["scenarios"][0]["changes"] = changes;
    crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:?}"))
}

/// What an agent or another window wrote.
#[test]
fn an_mu_class_and_an_attribute_of_the_users_own_show_with_what_the_model_has() {
    let mut seen = Seen::of(with_own(json!([
        { "classes": ["Production station"], "attribute": "checked", "value": false },
        { "classes": ["Production station"], "attribute": "tool_wear", "value": "60%" },
        { "classes": ["Production station"], "attribute": "spare", "value": "Belt" },
        { "classes": ["Production station"], "attribute": "runs", "value": 7 },
        { "objects": ["In"], "attribute": "mu_class", "value": "Door" }
    ])));
    assert_eq!(seen.table.columns().iter().map(What::label).collect::<Vec<_>>(), ["mu_class", "checked", "runs", "spare", "tool_wear"]);
    let stations = class("Production station");
    assert_eq!((changed(&seen.cell(&stations, "tool_wear")).0, seen.cell(&stations, "tool_wear").in_model.as_str()), ("60%", "each its own"));
    assert_eq!((changed(&seen.cell(&stations, "checked")).0, seen.cell(&stations, "checked").in_model.as_str()), ("no", "yes"));
    // One without a default starts at its type's own.
    assert_eq!((changed(&seen.cell(&stations, "runs")).0, seen.cell(&stations, "runs").in_model.as_str()), ("7", "0"));
    assert_eq!((changed(&seen.cell(&stations, "spare")).0, seen.cell(&stations, "spare").in_model.as_str()), ("Belt", "none"));
    assert_eq!(changed(&seen.cell(&object("In"), "mu_class")).0, "Door");
    assert!(seen.cell(&object("In"), "tool_wear").shut.unwrap().contains("has no tool_wear"));
}

#[test]
fn an_mu_class_is_picked_for_a_source() {
    let mut seen = Seen::of(with_own(json!([])));
    let labels = |seen: &Seen, named: Named| seen.facts.whats(&[named]).iter().map(What::label).collect::<Vec<_>>();
    assert!(labels(&seen, object("In")).contains(&"mu_class".to_string()) && !labels(&seen, object("M04")).contains(&"mu_class".to_string()));
    seen.table.add_lines([object("In")]);
    seen.table.add_column(seen.what("mu_class"));
    // Its value is one of the MU classes, not an object or another class.
    assert_eq!(seen.enter(&object("In"), "mu_class", "Dor"), None);
    let typing = seen.table.typing.as_ref().unwrap();
    assert!(typing.wrong.as_ref().unwrap().contains("MU, Door"), "{:?}", typing.wrong);
    let change = seen.pick(&object("In"), "mu_class", "Door").unwrap();
    seen.save(&change);
    let shown = seen.cell(&object("In"), "mu_class");
    assert_eq!((changed(&shown), shown.in_model.as_str()), (("Door", ""), "MU"));
    assert_eq!(row_json(&seen.model.scenarios[0].changes[0])["value"], "Door");
}

#[test]
fn attributes_of_the_users_own_are_offered_to_what_has_them() {
    let seen = Seen::of(with_own(json!([])));
    let own = |named: &[Named]| seen.facts.whats(named).iter().filter(|what| matches!(what.attribute, crabsim_model::Changeable::Own(_))).map(What::label).collect::<Vec<_>>();
    let every = ["checked", "factor", "next_belt", "note", "paint", "reach", "runs", "set_up", "spare", "tool_wear"];
    assert_eq!(own(&[object("M04")]), every, "by name, without the list, whose values no scenario changes");
    assert_eq!((own(&[]), own(&[object("Oven"), class("Production station")])), (every.map(str::to_string).to_vec(), every.map(str::to_string).to_vec()));
    assert_eq!(own(&[object("Oven")]), Vec::<String>::new());
    assert_eq!(seen.facts.value_type(&seen.what("next_belt")).unwrap().to_string(), "Object<Conveyor>");
}

/// Each is saved with its type's value, so that the same typed again changes nothing.
#[test]
fn an_attribute_of_the_users_own_is_typed_by_its_type() {
    let mut seen = Seen::of(with_own(json!([])));
    let stations = class("Production station");
    seen.table.add_lines([stations.clone()]);
    for (label, typed, written, shown) in [
        ("runs", "7", json!(7.0), "7"),
        ("factor", "2.5", json!(2.5), "2.5"),
        ("factor", "-10%", json!("-10%"), "-10%"),
        ("tool_wear", "60", json!("60%"), "60%"),
        ("tool_wear", "62.5%", json!("62.5%"), "62.5%"),
        ("set_up", "50s", json!("00:00:50"), "50s"),
        ("set_up", "+20%", json!("+20%"), "+20%"),
        ("reach", "600 mm", json!(0.6), "0.6"),
        ("note", "-10%", json!("-10%"), "-10%"),
        ("note", "7", json!("7"), "7"),
    ] {
        let what = seen.what(label);
        seen.table.add_column(what);
        let change = seen.enter(&stations, label, typed).unwrap_or_else(|| panic!("{label} {typed}: {:?}", seen.table.typing));
        seen.save(&change);
        let row = seen.model.scenarios[0].changes.iter().find(|row| row.attribute.name() == label).map(row_json).unwrap();
        assert!(row["value"] == written || row["value"].as_f64().is_some_and(|value| Some(value) == written.as_f64()), "{label}: {} is not {written}", row["value"]);
        assert_eq!(seen.cell(&stations, label).changed, shown, "{label}");
        // The model read from the file has the value as the window gave it.
        let again = with_own(json!(seen.model.scenarios[0].changes.iter().map(row_json).collect::<Vec<_>>()));
        assert_eq!(again.scenarios[0].changes, seen.model.scenarios[0].changes);
        assert_eq!(seen.enter(&stations, label, typed), None, "{label}: typed again it changes nothing");
        assert!(seen.table.typing.is_none());
    }
    let shown = seen.cell(&stations, "set_up");
    assert_eq!((changed(&shown), shown.in_model.as_str()), (("+20%", "54s"), "45s"));
    for (label, typed, why) in [("runs", "7.5", "isn't a whole number"), ("runs", "-10%", "fixed value"), ("factor", "much", "isn't a number"), ("tool_wear", "-10%", "fixed value"), ("set_up", "-100%", "less than 100%"), ("set_up", "quick", "isn't a time")] {
        assert_eq!(seen.enter(&stations, label, typed), None);
        let wrong = seen.table.typing.as_ref().unwrap().wrong.clone().unwrap();
        assert!(wrong.contains(why), "{label} {typed}: {wrong}");
    }
}

#[test]
fn an_attribute_of_the_users_own_with_few_values_is_picked() {
    let mut seen = Seen::of(with_own(json!([])));
    let stations = class("Production station");
    seen.table.add_lines([stations.clone()]);
    for (label, offers, shown, written) in [("checked", vec!["yes", "no"], "no", json!(false)), ("paint", vec!["red", "green"], "green", json!("green")), ("next_belt", vec!["Belt"], "Belt", json!("Belt")), ("spare", vec!["In", "M04", "M05", "Press, left", "Oven", "Belt", "Drain"], "Oven", json!("Oven"))] {
        seen.table.add_column(seen.what(label));
        seen.follow();
        seen.table.go_to(stations.clone(), Some(seen.what(label)), false, false);
        seen.table.begin("A bad month", &seen.facts, false);
        let typing = seen.table.typing.as_ref().unwrap();
        assert!(typing.picked);
        assert_eq!(typing.offered.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), offers);
        let change = seen.pick(&stations, label, shown).unwrap();
        seen.save(&change);
        assert_eq!(seen.cell(&stations, label).changed, shown);
        assert_eq!(row_json(seen.model.scenarios[0].changes.iter().find(|row| row.attribute.name() == label).unwrap())["value"], written);
    }
    assert_eq!(seen.cell(&stations, "paint").in_model, "red");
    // One changed to name no object says so.
    let mut seen = Seen::of(with_own(json!([{ "classes": ["Production station"], "attribute": "next_belt", "value": "" }])));
    assert_eq!(seen.cell(&stations, "next_belt").changed, "none");
}

/// A scenario changes no list's values: its row is a problem, and nothing is typed in its cell.
#[test]
fn a_row_for_a_list_isnt_typed_in() {
    let mut seen = Seen::of(with_own(json!([{ "classes": ["Production station"], "attribute": "plan", "value": "2min" }])));
    let stations = class("Production station");
    let shown = seen.cell(&stations, "plan");
    assert!(shown.shut.is_some() && shown.said.as_ref().unwrap().1, "{shown:?}");
    assert_eq!((shown.changed.as_str(), shown.holds.as_str()), ("2min", ""));
}

/// Its orders say how many a Source makes only while it has them.
#[test]
fn a_source_given_an_mu_class_in_place_of_its_orders_has_a_limit_to_change() {
    let mut file: serde_json::Value = serde_json::from_str(LINE).unwrap();
    file["format_version"] = json!(5);
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Door", "parent": "MU" }));
    file["instances"][0]["attributes"] = json!({ "interval": "60", "orders": "Work" });
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Work", "class": "Order list", "position": { "x": 0, "y": 3 }, "attributes": { "rows": [["Door", 5, null]] } }));
    let limit = json!({ "classes": ["Source"], "attribute": "limit", "value": 20 });
    file["scenarios"][0]["changes"] = json!([{ "objects": ["In"], "attribute": "mu_class", "value": "Door" }, limit]);
    let load = |file: &serde_json::Value| crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:?}"));
    let mut seen = Seen::of(load(&file));
    for line in [class("Source"), object("In")] {
        let shows = seen.cell(&line, "limit");
        assert_eq!((shows.shut.as_deref(), shows.in_model.as_str()), (None, "by its orders"), "{line:?}");
    }
    assert_eq!(changed(&seen.cell(&class("Source"), "limit")).0, "20");
    // Without the MU class it still works its orders off.
    file["scenarios"][0]["changes"] = json!([limit]);
    assert!(Seen::of(load(&file)).cell(&class("Source"), "limit").shut.is_some());
}
