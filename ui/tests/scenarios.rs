//! A scenario's changed values as the window's rows take them (ADR 0043, spec issue 386): the
//! objects typed as one text, names suggested, the objects selected on the canvas, what can be
//! changed of them, the value, and what stands beside the row. No window.

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::{ChangedValue, Model};
use crabsim_ui::scenarios::{row_json, typed_time, Facts, Kind, RowEdit, ScenarioEdit, Unclear, What};
use crabsim_ui::status::{RowPlace, StatusTab};
use crabsim_ui::workspace::Workspace;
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

/// A row with these objects typed.
fn typed(objects: &str) -> RowEdit {
    RowEdit { objects: objects.to_string(), ..RowEdit::default() }
}

fn what(facts: &Facts, edit: &RowEdit, label: &str) -> What {
    let whats = facts.whats(edit);
    whats.iter().find(|what| what.label() == label).cloned().unwrap_or_else(|| panic!("no {label} in {:?}", whats.iter().map(What::label).collect::<Vec<_>>()))
}

/// A whole row, typed.
fn row(objects: &str, label: &str, value: &str) -> Result<ChangedValue, String> {
    let facts = facts();
    let mut edit = typed(objects);
    edit.choose(what(&facts, &edit, label));
    edit.value = value.to_string();
    edit.row(&facts)
}

#[test]
fn a_row_of_the_file_reads_as_one_line_of_fields_and_back() {
    let facts = facts();
    let scenario = &model().scenarios[0];
    let edit = RowEdit::of(&scenario.changes[0]);
    assert_eq!((edit.objects.as_str(), edit.what.as_ref().unwrap().label().as_str(), edit.value.as_str()), ("Production station except M05", "availability", "94%"));
    assert!(!edit.changed());
    for changed in &scenario.changes {
        assert_eq!(RowEdit::of(changed).row(&facts).as_ref(), Ok(changed));
    }
    let settings = ScenarioEdit::of(scenario, true);
    assert_eq!((settings.length.as_str(), settings.warm_up.as_str(), settings.observations.as_str()), ("20d", "1d", "20"));
    assert_eq!(settings.checked().unwrap(), json!({ "length": "20d", "warm_up": "1d", "observations": 20 }), "whether it runs by itself is said only once changed");
    assert_eq!(typed_time(crabsim::time::parse_time("1:30:00").unwrap()), "90min");
}

#[test]
fn objects_and_classes_are_typed_as_one_text() {
    let facts = facts();
    let which = |text: &str| typed(text).which(&facts);
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let both = which("Production station, Belt except M05, Press, left").unwrap();
    assert_eq!((both.classes, both.objects), (names(&["Production station"]), names(&["Belt"])));
    assert_eq!(both.except.objects, names(&["M05", "Press, left"]), "a name with a comma in it is one name");
    assert!(which("all objects").unwrap().all && which("All objects except Oven").unwrap().all);
    assert_eq!(which("  "), Err(Unclear::Nothing));
    assert_eq!(which("except M05"), Err(Unclear::Nothing));
    // The Drain is an object and a class.
    assert_eq!(which("Drain"), Err(Unclear::Both("Drain".to_string())));
    let mut drain = typed("Drain");
    drain.mean("Drain", Kind::Class);
    assert_eq!(drain.which(&facts).unwrap().classes, names(&["Drain"]));
    // A name nothing has goes to the model, which says what is wrong with it.
    assert_eq!(which("M99").unwrap().objects, names(&["M99"]));
}

#[test]
fn names_are_suggested_for_the_one_being_typed() {
    let facts = facts();
    let shown = |text: &str| {
        let list = typed(text).suggestions(&facts);
        (0..list.len()).map(|row| list.row(row).unwrap().clone()).collect::<Vec<_>>()
    };
    let offered = |text: &str| shown(text).into_iter().map(|entry| entry.name).collect::<Vec<_>>();
    assert_eq!(offered("Prod"), ["Production station"]);
    assert_eq!(offered("production_st"), ["Production station"], "whatever the case, a space as `_` too");
    assert_eq!(offered("M04, M0"), ["M04", "M05"]);
    assert_eq!(offered("Production station except M0"), ["M04", "M05"]);
    assert_eq!(offered("").first().map(String::as_str), Some("all objects"));
    assert!(!offered("M04, ").contains(&"all objects".to_string()), "it stands alone");
    assert!(offered("M04").is_empty(), "a whole name needs none");
    let drains = shown("Drain");
    assert_eq!(drains[..2].iter().map(|entry| entry.says.as_str()).collect::<Vec<_>>(), ["class, 1 object", "Drain"], "which of the two is meant");
    let mut edit = typed("M04, Prod");
    assert!(edit.completes(&facts));
    let first = edit.suggestions(&facts).row(0).unwrap().clone();
    edit.complete(&first, &facts);
    assert_eq!(edit.objects, "M04, Production station");
    assert!(!edit.completes(&facts));
}

#[test]
fn the_objects_selected_on_the_canvas_go_into_the_row_being_written() {
    let facts = facts();
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let mut tab = StatusTab::new();
    tab.row_for_selected("A bad month").take(&names(&["M04", "M05"]), &facts);
    let new = ("A bad month".to_string(), RowPlace::New);
    assert_eq!(tab.rows[&new].objects, "M04, M05");
    // Into the same row again, those it has once.
    tab.row_for_selected("A bad month").take(&names(&["M05", "Drain"]), &facts);
    assert_eq!(tab.rows[&new].objects, "M04, M05, Drain");
    assert_eq!(tab.rows[&new].which(&facts).unwrap().objects, names(&["M04", "M05", "Drain"]), "what was selected is an object, not the class");
    // Before what is left out.
    let mut edit = typed("Production station except M05");
    edit.take(&names(&["Belt"]), &facts);
    assert_eq!(edit.objects, "Production station, Belt except M05");
}

#[test]
fn only_what_the_objects_have_can_be_changed() {
    let facts = facts();
    let labels = |text: &str| facts.whats(&typed(text)).iter().map(What::label).collect::<Vec<_>>();
    let belt = labels("Belt");
    assert!(belt.contains(&"speed".to_string()) && !belt.contains(&"process_time".to_string()) && !belt.contains(&"breakdowns".to_string()), "{belt:?}");
    let oven = labels("Oven");
    assert!(oven.contains(&"availability of Motor".to_string()) && oven.contains(&"availability".to_string()), "{oven:?}");
    assert!(!labels("M04").iter().any(|label| label.contains(" of Fault")), "one profile needs no name");
    // Breakdowns are only turned off.
    let mut edit = typed("M04");
    edit.choose(what(&facts, &edit, "breakdowns"));
    assert_eq!(edit.value, "off");
    edit.choose(what(&facts, &edit, "process_time"));
    assert_eq!(edit.value, "");
}

#[test]
fn a_value_is_typed_as_a_person_writes_it() {
    let value = |label: &str, objects: &str, typed: &str| row(objects, label, typed).map(|row| row_json(&row)["value"].clone());
    assert_eq!(value("availability", "M04", "94%").unwrap(), json!("94%"));
    assert_eq!(value("availability", "M04", "94").unwrap(), json!("94%"), "the sign left out");
    assert_eq!(value("speed", "Belt", "-10%").unwrap(), json!("-10%"));
    assert_eq!(value("speed", "Belt", "0.4").unwrap(), json!(0.4));
    assert!(value("process_time", "M04", "45s").is_ok() && value("process_time", "M04", "45").is_ok());
    assert!(value("process_time", "M04", "quick").is_err());
    assert!(row("M04", "process_time", "  ").unwrap_err().starts_with("Give the value"));
}

#[test]
fn beside_a_row_stands_what_it_reaches_and_what_that_has_in_the_model() {
    let model = model();
    let mut facts = facts();
    let scenario = &model.scenarios[0];
    let mut look = |changed: ChangedValue| {
        let rows = [scenario.changes.clone(), vec![changed]].concat();
        facts.look(&model, scenario, &rows, rows.len() - 1).unwrap().map(|beside| beside.says)
    };
    assert_eq!(look(row("Production station except M05", "availability", "94%").unwrap()).unwrap(), "2 stations, 97% in the model");
    assert_eq!(look(row("M04, Oven", "breakdowns", "off").unwrap()).unwrap(), "2 stations");
    assert_eq!(look(row("Production station", "process_time", "+10%").unwrap()).unwrap(), "3 stations, each from its own process_time");
    assert_eq!(look(row("Belt", "speed", "-10%").unwrap()).unwrap(), "1 conveyor, 0.5 in the model, 0.405 here", "from what the row above left");
    assert_eq!(look(row("Belt", "speed", "0.3").unwrap()).unwrap(), "1 conveyor, 0.5 in the model");
    assert_eq!(look(row("M04", "detour", "Oven").unwrap()).unwrap(), "1 station, none in the model");
    assert!(look(row("M04", "detour", "Ofen").unwrap()).unwrap_err().contains("did you mean `Oven`?"));
    let wrong = look(ChangedValue { objects: vec!["M99".to_string()], classes: Vec::new(), ..row("M04", "process_time", "45s").unwrap() }).unwrap_err();
    assert!(wrong.contains("M99"), "{wrong}");
}

#[test]
fn what_is_typed_in_a_row_stays_with_it_as_the_file_changes() {
    let changes = model().scenarios[0].changes.clone();
    let mut tab = StatusTab::new();
    let mut edit = RowEdit::of(&changes[1]);
    edit.value = "-20%".to_string();
    let key = |at: usize| ("A bad month".to_string(), RowPlace::At(at));
    tab.rows.insert(key(1), edit.clone());
    assert!(tab.has_unsaved_rows("A bad month"));
    assert!(!tab.follow_rows("A bad month", &changes) && tab.rows.contains_key(&key(1)));
    // The row above it goes, by an agent or undo: it moves up.
    assert!(!tab.follow_rows("A bad month", &changes[1..]));
    assert_eq!(tab.rows[&key(0)], edit);
    // Its own row goes.
    assert!(tab.follow_rows("A bad month", &changes[..1]) && tab.rows.is_empty());
}

#[test]
fn a_row_is_saved_through_the_catalogue_and_undone() {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-scenario-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    Catalogue::open(Settings::new(&folder, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
    let mut workspace = Workspace::open(&folder);
    assert!(workspace.open_model("line.json"));
    let mut rows = workspace.latest().scenarios[0].changes.clone();
    rows[0] = row("Production station", "availability", "90%").unwrap();
    rows.push(row("M04, Oven", "breakdowns", "off").unwrap());
    workspace.set_scenario_rows("A bad month", &rows, false).unwrap();
    workspace.check();
    assert_eq!(workspace.latest().scenarios[0].changes, rows);
    assert_eq!(workspace.status().unwrap().scenarios[0].problems, Vec::<String>::new());
    workspace.undo(1, false).unwrap();
    workspace.check();
    assert_eq!(workspace.latest().scenarios[0].changes, model().scenarios[0].changes);
    // One naming nothing keeps the scenario from running, and Validate lists it.
    let nothing = ChangedValue { objects: vec!["M99".to_string()], ..row("M04", "process_time", "45s").unwrap() };
    workspace.set_scenario_rows("A bad month", &[nothing], false).unwrap();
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
/// has those of the version before: of a model whose objects can be others, by their places.
#[test]
fn facts_older_than_the_model_say_only_what_they_said() {
    let before = model();
    let mut facts = Facts::worked_out(&before, Some("a hash"));
    let mut now = before.clone();
    now.instances.push(crabsim_model::Instance { name: "M06".to_string(), ..now.instances[1].clone() });
    now.scenarios[0].changes[0].except = Default::default();
    facts.outdated = !facts.is_of(Some("another hash"));
    assert!(facts.outdated);
    let (old, new) = (&before.scenarios[0], &now.scenarios[0]);
    assert_eq!(facts.look(&now, old, &old.changes, 0).unwrap().unwrap().says, "2 stations, 97% in the model", "a row as it was");
    assert_eq!(facts.look(&now, new, &new.changes, 0), None, "a new one waits");
    let mut facts = Facts::worked_out(&now, Some("another hash"));
    assert!(facts.look(&now, new, &new.changes, 0).unwrap().unwrap().says.starts_with("4 stations"));
}
