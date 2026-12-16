//! An observer's fields (ADR 0038): `on_change` read into rows, one per entry of its `when`, each
//! row written back as the file writes it, checked as the model file reads it, and saved. No
//! window, as in the other UI tests.

use crabsim::AttributeType;
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::expect::Comparison;
use crabsim_model::State;
use crabsim_ui::attributes::Form;
use crabsim_ui::observer::{EntryRow, How, ObserverForm, Watch, Watchable};
use crabsim_ui::workspace::Workspace;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// What a Station can watch, as `Workspace::watchable` gives it.
fn station() -> Vec<Watchable> {
    vec![
        Watchable { name: "state".into(), kind: Watch::State(State::of("Station").to_vec()) },
        Watchable { name: "mus".into(), kind: Watch::Mus },
        Watchable { name: "process_time".into(), kind: Watch::ProcessTime },
    ]
}

#[test]
fn each_entry_reads_as_a_row_and_is_written_back_as_the_file_writes_it() {
    let given = json!({ "code": { "function": "lines.react" }, "when": ["state in failed, blocked", "state != busy", "mus >= 3", "process_time > 90s", "state", "mus >"] });
    let form = ObserverForm::from_value(Some(&given));
    let rows = form.when.as_ref().unwrap();
    assert_eq!(rows[0].how, How::OneOf);
    assert_eq!(rows[0].states, [State::Failed, State::Blocked]);
    assert_eq!(rows[1].how, How::NoneOf);
    assert_eq!((rows[2].value.as_str(), rows[2].how, rows[2].text.as_str()), ("mus", How::Compare(Comparison::AtLeast), "3"));
    assert_eq!(rows[4].how, How::Every);
    assert_eq!(rows[5].written.as_deref(), Some("mus >"), "an entry that doesn't read is kept as written");
    let entries: Vec<String> = rows.iter().map(EntryRow::entry).collect();
    assert_eq!(entries, ["state in failed, blocked", "state != busy", "mus >= 3", "process_time > 90s", "state", "mus >"]);
    assert!(form.matches(Some(&given)), "as read, nothing waits to be applied");
}

#[test]
fn ticking_states_writes_one_with_equals_and_several_as_a_list() {
    let mut row = EntryRow::every("state");
    row.how = How::OneOf;
    assert_eq!(row.own_problem().as_deref(), Some("Tick at least one state."));
    row.states = vec![State::Failed];
    assert_eq!(row.entry(), "state = failed");
    row.states.push(State::Blocked);
    assert_eq!(row.entry(), "state in failed, blocked");
    row.how = How::NoneOf;
    assert_eq!(row.entry(), "state not in failed, blocked");
    row.states.truncate(1);
    assert_eq!(row.entry(), "state != failed");
}

#[test]
fn a_row_offers_the_comparisons_its_value_takes_and_keeps_what_still_fits() {
    let values = station();
    assert_eq!(values[0].kind.hows(), [How::Every, How::OneOf, How::NoneOf]);
    assert_eq!(values[1].kind.hows().len(), 7, "every change and six comparisons");
    let text = Watch::Attribute { kind: AttributeType::Text, texts: vec!["good".into(), "scrap".into()] };
    assert_eq!(text.hows(), [How::Every, How::Compare(Comparison::Equal), How::Compare(Comparison::NotEqual)]);
    assert_eq!(text.choices(), ["good", "scrap"]);

    let mut row = EntryRow::every("mus");
    row.how = How::Compare(Comparison::Above);
    row.text = "3".into();
    row.watch(&values[2]);
    assert_eq!(row.how, How::Compare(Comparison::Above), "a process time compares as a count does");
    row.watch(&values[0]);
    assert_eq!(row.how, How::Every, "a state isn't compared with >");
    assert_eq!(row.entry(), "state");
}

#[test]
fn a_new_observer_watches_its_first_value_and_rows_are_added_at_the_end() {
    let mut form = ObserverForm::from_value(None);
    form.watchable = station();
    assert_eq!(form.value().unwrap(), json!(null), "no function, no observer");
    form.code.choose("lines.react");
    form.start();
    assert_eq!(form.value().unwrap(), json!({ "code": { "function": "lines.react" }, "when": ["state"] }), "every change of state, not of everything");
    form.add_row();
    form.add_row();
    let values: Vec<&str> = form.when.as_ref().unwrap().iter().map(|row| row.value.as_str()).collect();
    assert_eq!(values, ["state", "mus", "process_time"], "each new row watches a value no row watches yet");

    form.when = None;
    assert_eq!(form.value().unwrap(), json!({ "code": { "function": "lines.react" } }), "every change of every value leaves `when` out");
    form.when = Some(Vec::new());
    assert!(form.value().is_err(), "only these with none is no observer at all");
}

#[test]
fn taking_out_a_row_others_follow_asks_first() {
    let given = json!({ "code": { "function": "lines.react" }, "when": ["state", "mus >= 3", "process_time > 90s"] });
    let mut form = ObserverForm::from_value(Some(&given));
    assert!(!form.remove_row(0), "entries 1 and 2 would take other numbers");
    assert_eq!(form.removing, Some(0));
    assert_eq!(form.when.as_ref().unwrap().len(), 3, "nothing is taken out yet");
    form.confirm_removal();
    let entries: Vec<String> = form.when.as_ref().unwrap().iter().map(EntryRow::entry).collect();
    assert_eq!(entries, ["mus >= 3", "process_time > 90s"]);
    assert!(form.remove_row(1), "the last row moves no other");
    assert_eq!(form.when.as_ref().unwrap().len(), 1);
}

#[test]
fn a_row_the_model_file_wouldnt_read_holds_the_value_back() {
    let given = json!({ "code": { "function": "lines.react" }, "when": ["mus >= 3"] });
    let mut form = ObserverForm::from_value(Some(&given));
    form.when.as_mut().unwrap()[0].text = "2.5".into();
    form.check(|entry| (entry == "mus >= 2.5").then(|| "`mus` is compared with a whole number".to_string()));
    assert_eq!(form.when.as_ref().unwrap()[0].problem.as_deref(), Some("`mus` is compared with a whole number"));
    assert_eq!(form.value().unwrap_err(), "Change the entries marked first.");
    form.when.as_mut().unwrap()[0].text = "2".into();
    form.check(|_| None);
    assert_eq!(form.value().unwrap(), json!({ "code": { "function": "lines.react" }, "when": ["mus >= 2"] }));
}

// ---------- Through the workspace ----------

const LINE: &str = r#"{"format_version":3,"classes":[
  {"name":"Part","parent":"MU","attributes":{"mu_attributes":{"quality":{"type":"text","default":"good"},"order":{"type":"int"}}}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10","mu_class":"Part","mu_values":{"quality":"scrap"}}},
  {"name":"Press","class":"Station","position":{"x":5,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":10,"y":0}}],"connections":[
  {"from":"In","to":"Press","exit":1,"entrance":1},
  {"from":"Press","to":"Out","exit":1,"entrance":1}]}"#;

struct Folder(PathBuf);

impl Folder {
    /// `line.json` with the example module in `code/`.
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-observer-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("code")).unwrap();
        std::fs::copy(crabsim_code::testing::routing(), path.join("code/routing.wasm")).unwrap();
        let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_an_observer_can_watch_comes_from_what_it_is_on() {
    let folder = Folder::new("watchable");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    assert_eq!(workspace.watchable("Station"), station());
    let drain: Vec<String> = workspace.watchable("Drain").into_iter().map(|value| value.name).collect();
    assert_eq!(drain, ["state", "mus"], "a Drain has no process time");
    let part = workspace.watchable("Part");
    assert_eq!(part.iter().map(|value| value.name.as_str()).collect::<Vec<_>>(), ["quality", "order"]);
    assert_eq!(part[0].kind, Watch::Attribute { kind: AttributeType::Text, texts: vec!["good".into(), "scrap".into()] });
    assert_eq!(part[1].kind, Watch::Attribute { kind: AttributeType::Int, texts: Vec::new() });
    assert!(workspace.watchable("Nowhere").is_empty());
}

#[test]
fn an_observer_made_in_an_object_window_is_checked_and_saved() {
    let folder = Folder::new("save");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    let mut forms = std::collections::HashMap::new();
    forms.insert("on_change".to_string(), Form::for_attribute("on_change", None, State::of("Station"), &workspace.names()));
    workspace.observe(&mut forms, &["Station"]);
    let observer = forms.get_mut("on_change").unwrap().observer.as_mut().unwrap();
    assert!(observer.code.functions.iter().any(|function| function.function == "routing.pass"), "the code folder's functions are offered");
    assert_eq!(observer.classes, ["Station"]);
    observer.code.choose("routing.pass");
    observer.start();
    observer.add_row();
    let row = &mut observer.when.as_mut().unwrap()[1];
    row.how = How::Compare(Comparison::AtLeast);
    row.text = "2.5".into();
    observer.check(|entry| workspace.observer_entry_problem("Station", entry));
    assert!(observer.when.as_ref().unwrap()[1].problem.as_deref().is_some_and(|problem| problem.contains("whole number")), "{:?}", observer.when);
    observer.when.as_mut().unwrap()[1].text = "3".into();
    observer.check(|entry| workspace.observer_entry_problem("Station", entry));
    let value = forms["on_change"].value().unwrap();
    assert_eq!(value, json!({ "code": { "function": "routing.pass" }, "when": ["state", "mus >= 3"] }));
    workspace.set_attribute("Press", "on_change", value.clone(), false).unwrap();
    let saved = workspace.attributes("Press").unwrap().into_iter().find(|view| view.attribute == "on_change").unwrap();
    assert_eq!(saved.value, Some(value));
    assert!(forms["on_change"].matches(saved.value.as_ref()));
}
