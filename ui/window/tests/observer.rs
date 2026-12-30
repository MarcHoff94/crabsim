//! An observer's table (ADR 0038 amended): `on_change` as one row per observed attribute, each
//! with where it comes from, offered only the functions taking its attribute's `Change<T>`, and
//! each row set, switched off or restored on its own through the workspace. No window, as in the
//! other UI tests.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::Applies;
use crabsim_model::State;
use crabsim_window::attributes::{CodeFunction, Form};
use crabsim_window::inspector::AttributeChange;
use crabsim_window::observer::{row_words, summary, Observable, ObserverTable};
use crabsim_window::workspace::Workspace;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn functions() -> Vec<CodeFunction> {
    vec![
        CodeFunction::from_listed("lines.down_or_up", &["group: String".into(), "change: Change<Bool>".into()]).observing(Some("Change<Bool>")),
        CodeFunction::from_listed("lines.count", &["change: Change<Int>".into()]).observing(Some("Change<Int>")),
        CodeFunction::from_listed("lines.route", &["n: Int".into()]),
    ]
}

fn station() -> Vec<Observable> {
    [("state", "Change<State>"), ("failed", "Change<Bool>"), ("blocked", "Change<Bool>"), ("mus", "Change<Int>")]
        .map(|(attribute, change)| Observable { attribute: attribute.into(), change: change.into() })
        .to_vec()
}

#[test]
fn each_row_reads_with_where_it_comes_from_and_changes_only_itself() {
    let rows = [
        json!({ "attribute": "failed", "value": { "function": "lines.down_or_up", "with": { "group": "F03" } }, "applies": "inherited", "class": "Seat station" }),
        json!({ "attribute": "blocked", "value": "off", "applies": "off", "class": "Seat station" }),
        json!({ "attribute": "mus", "value": { "function": "lines.count" }, "applies": "own" }),
        json!({ "attribute": "idle", "value": { "function": "lines.down_or_up", "with": { "group": "F04" } }, "applies": "replaces", "class": "Seat station" }),
    ];
    let table = ObserverTable::from_rows(&rows);
    let applies: Vec<&Applies> = table.rows.iter().map(|row| &row.applies).collect();
    assert_eq!(applies, [&Applies::Inherited("Seat station".into()), &Applies::Off("Seat station".into()), &Applies::Own, &Applies::Replaces("Seat station".into())]);
    let [failed, blocked, mus, idle] = &table.rows[..] else { panic!() };
    assert_eq!(failed.code.function, "lines.down_or_up");
    assert_eq!(failed.code.parameters[0].text, "F03");
    assert!(!failed.waiting(), "as read, nothing waits to be applied");

    assert_eq!(failed.switch_off(), Some(AttributeChange::Set("on_change.failed".into(), json!("off"))));
    assert_eq!(failed.restore(), None, "a class's row as it is isn't the instance's to take away");
    assert_eq!(blocked.restore(), Some(AttributeChange::Restore("on_change.blocked".into())), "a switched-off row comes back");
    assert_eq!(idle.restore(), Some(AttributeChange::Restore("on_change.idle".into())), "a replaced row comes back");
    assert_eq!(mus.restore(), Some(AttributeChange::Restore("on_change.mus".into())), "its own row goes");
    assert_eq!(mus.switch_off(), None);
    assert!(!blocked.calls() && failed.calls());
    assert_eq!((failed.source().as_str(), blocked.source().as_str(), mus.source().as_str()), ("from class Seat station", "class Seat station's, switched off", "set here"));
    assert_eq!(row_words(&failed.given), "lines.down_or_up, group F03");
    assert_eq!(row_words(&blocked.given), "off");
}

#[test]
fn changing_a_class_row_saves_it_as_the_objects_own_in_its_place() {
    let rows = [json!({ "attribute": "failed", "value": { "function": "lines.down_or_up", "with": { "group": "F03" } }, "applies": "inherited", "class": "Seat station" })];
    let mut table = ObserverTable::from_rows(&rows);
    table.observable = station();
    table.declare(&functions(), &Default::default());
    let row = &mut table.rows[0];
    row.code.parameters[0].text = "F07".into();
    assert!(row.waiting());
    assert_eq!(row.apply().unwrap(), AttributeChange::Set("on_change.failed".into(), json!({ "function": "lines.down_or_up", "with": { "group": "F07" } })));
    row.code.parameters[0].text.clear();
    assert_eq!(row.apply().unwrap_err(), "give `group` a value");
    row.reset();
    assert!(!row.waiting(), "reset to what the file has");
}

#[test]
fn a_row_is_offered_only_the_functions_its_attribute_fits_and_adds_only_what_no_row_observes() {
    let rows = [json!({ "attribute": "failed", "value": { "function": "lines.down_or_up", "with": { "group": "F03" } }, "applies": "inherited", "class": "Seat station" })];
    let mut table = ObserverTable::from_rows(&rows);
    table.observable = station();
    table.declare(&functions(), &Default::default());
    let offered: Vec<&str> = table.rows[0].code.functions.iter().map(|function| function.function.as_str()).collect();
    assert_eq!(offered, ["lines.down_or_up"], "a row on `failed` takes a Change<Bool>");
    assert_eq!(table.rows[0].code.parameters.len(), 1, "the change isn't a field: the call gives it, not `with`");
    assert!(table.fitting("state").is_empty(), "no function takes a Change<State>");

    let addable: Vec<&str> = table.addable().into_iter().map(|observable| observable.attribute.as_str()).collect();
    assert_eq!(addable, ["state", "blocked", "mus"], "`failed` has its class's row, changed in its place");
    table.add("mus");
    let new = table.adding.as_ref().unwrap();
    assert_eq!(new.code.function, "lines.count", "the only function that fits is chosen at once");
    assert_eq!(new.apply().unwrap(), AttributeChange::Set("on_change.mus".into(), json!({ "function": "lines.count" })));
    table.add("blocked");
    assert_eq!(table.adding.as_ref().unwrap().code.function, "lines.down_or_up");
    assert!(table.adding.as_ref().unwrap().apply().is_err(), "its `group` waits for a value");
}

#[test]
fn a_hook_is_never_offered_a_function_taking_a_change() {
    let names = crabsim_window::attributes::Names { functions: functions(), ..Default::default() };
    let form = Form::for_attribute("on_exit", None, &[], &names);
    let hooks: Vec<&str> = form.hook.as_ref().unwrap().functions.iter().map(|function| function.function.as_str()).collect();
    assert_eq!(hooks, ["lines.route"]);
}

/// A function that takes a row's change but gives something back isn't offered, and one the file
/// names says why it doesn't fit.
#[test]
fn a_row_is_never_offered_a_function_that_gives_something_back() {
    let answers = CodeFunction::from_listed("lines.decide", &["change: Change<Int>".into()]).observing(Some("Change<Int>")).giving(Some("Answer"));
    let mut table = ObserverTable::from_rows(&[]);
    table.observable = station();
    table.declare(&functions().into_iter().chain([answers]).collect::<Vec<_>>(), &Default::default());
    let fitting: Vec<String> = table.fitting("mus").into_iter().map(|function| function.function).collect();
    assert_eq!(fitting, ["lines.count"]);
    table.add("mus");
    let code = &mut table.adding.as_mut().unwrap().code;
    code.choose("lines.decide");
    assert_eq!(code.shown(), "lines.decide (gives back Answer)");
}

#[test]
fn the_folded_header_names_each_row_and_its_function() {
    assert_eq!(summary(&json!({ "failed": { "function": "lines.down_or_up", "with": { "group": "F03" } }, "mus": { "function": "lines.count" } })), "failed: lines.down_or_up; mus: lines.count");
    assert_eq!(summary(&json!({ "blocked": "off" })), "blocked: off");
}

// ---------- Through the workspace ----------

const LINE: &str = r#"{"format_version":3,"classes":[
  {"name":"Seat station","parent":"Station","attributes":{"process_time":"5","on_change":{"failed":{"function":"routing.watch"},"blocked":{"function":"routing.watch"}}}},
  {"name":"Part","parent":"MU","attributes":{"mu_attributes":{"quality":{"type":"text","default":"good"},"order":{"type":"int"}}}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10","mu_class":"Part"}},
  {"name":"Press","class":"Seat station","position":{"x":5,"y":0},"attributes":{"on_change":{"blocked":"off"}}},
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
        std::fs::create_dir_all(&path).unwrap();
        for_tests::put_in(&path, "code/routing.wasm", std::fs::read(crabsim_code::testing::routing()).unwrap());
        let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The table of `target`'s window, as an object or class window makes it.
fn table_of(workspace: &Workspace, target: Value, class: &str) -> ObserverTable {
    let names = workspace.names();
    let mut forms = HashMap::new();
    forms.insert("on_change".to_string(), Form::for_attribute("on_change", None, State::of("Station"), &names));
    workspace.observe(&mut forms, target, class);
    forms.remove("on_change").unwrap().observer.unwrap()
}

fn rows(table: &ObserverTable) -> Vec<(&str, &Applies)> {
    table.rows.iter().map(|row| (row.attribute.as_str(), &row.applies)).collect()
}

#[test]
fn an_object_windows_table_shows_its_classes_rows_and_its_own() {
    let folder = Folder::new("rows");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    let class = || "Seat station".to_string();
    assert_eq!(rows(&table), [("failed", &Applies::Inherited(class())), ("blocked", &Applies::Off(class()))]);
    let observable: Vec<&str> = table.observable.iter().map(|observable| observable.attribute.as_str()).collect();
    assert_eq!(observable[..3], ["state", "busy", "loading"]);
    assert!(observable.contains(&"failed") && observable.contains(&"mus") && observable.contains(&"process_time"));
    assert_eq!(table.change_of("failed"), Some("Change<Bool>"));
    assert_eq!(table.change_of("mus"), Some("Change<Int>"));
    let offered: Vec<&str> = table.rows[0].code.functions.iter().map(|function| function.function.as_str()).collect();
    assert_eq!(offered, ["routing.watch"], "only the example's function taking a Change<Bool>");
    assert!(table.fitting("mus").is_empty());

    // The class window shows the class's own rows.
    let class_table = table_of(&workspace, json!({ "class": "Seat station" }), "Seat station");
    assert_eq!(rows(&class_table), [("failed", &Applies::Own), ("blocked", &Applies::Own)]);
    // An MU class observes its declared attributes.
    let part = table_of(&workspace, json!({ "class": "Part" }), "Part");
    let observable: Vec<(&str, &str)> = part.observable.iter().map(|observable| (observable.attribute.as_str(), observable.change.as_str())).collect();
    assert_eq!(observable, [("quality", "Change<String>"), ("order", "Change<Int>")], "in the order it declares them");
}

#[test]
fn each_row_is_switched_off_added_and_restored_on_its_own() {
    let folder = Folder::new("save");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let apply = |workspace: &mut Workspace, change: AttributeChange| match change.clone() {
        AttributeChange::Set(attribute, value) => workspace.set_attribute("Press", &attribute, value, false),
        AttributeChange::Restore(attribute) => workspace.restore("Press", &attribute, false),
        AttributeChange::OpenTable(_) | AttributeChange::OpenOrders(_) | AttributeChange::AddOrders => panic!("no observer asks for {change:?}"),
    };
    let class = || "Seat station".to_string();

    let table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    apply(&mut workspace, table.rows[0].switch_off().unwrap()).unwrap();
    let table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    assert_eq!(rows(&table), [("failed", &Applies::Off(class())), ("blocked", &Applies::Off(class()))]);

    apply(&mut workspace, table.rows[1].restore().unwrap()).unwrap();
    let mut table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    assert_eq!(rows(&table), [("failed", &Applies::Off(class())), ("blocked", &Applies::Inherited(class()))], "the class's row on `blocked` is back");

    table.add("idle");
    let new = table.adding.as_ref().unwrap();
    assert_eq!(new.code.function, "routing.watch");
    apply(&mut workspace, new.apply().unwrap()).unwrap();
    let table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    assert_eq!(rows(&table)[2], ("idle", &Applies::Own));
    let saved = workspace.attributes("Press").unwrap().into_iter().find(|view| view.attribute == "on_change").unwrap();
    assert_eq!(saved.value, Some(json!({ "blocked": { "function": "routing.watch" }, "idle": { "function": "routing.watch" } })), "the rows that call");
    assert!(workspace.validate().is_ok_and(|found| found.iter().all(|issue| issue.warning)), "the model file reads the table");

    apply(&mut workspace, table.rows[2].restore().unwrap()).unwrap();
    let table = table_of(&workspace, json!({ "instance": "Press" }), "Seat station");
    assert_eq!(table.rows.len(), 2, "its own row is gone");
}

/// A row changed or being added and not applied stays when the table is read again, unless the
/// file has another there by then, which is named.
#[test]
fn rows_not_applied_stay_until_the_file_has_others() {
    let folder = Folder::new("typed");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let press = || json!({ "instance": "Press" });
    let mut typed = table_of(&workspace, press(), "Seat station");
    typed.add("idle");
    typed.rows[0].code.choose("");
    assert!(typed.rows[0].waiting());

    let mut table = table_of(&workspace, press(), "Seat station");
    assert_eq!(table.keep_typed(typed.clone(), None), Vec::<String>::new());
    assert!(table.rows[0].waiting(), "no function chosen for the class's row");
    assert_eq!(table.adding, typed.adding);

    // Its own rows on both, saved by someone else.
    for attribute in ["on_change.failed", "on_change.idle"] {
        workspace.set_attribute("Press", attribute, json!("off"), false).or_else(|_| workspace.set_attribute("Press", attribute, json!({ "function": "routing.watch" }), false)).unwrap();
    }
    let fresh = table_of(&workspace, press(), "Seat station");
    let mut table = fresh.clone();
    assert_eq!(table.keep_typed(typed.clone(), None), ["failed"], "the row added is the one the file has");
    assert_eq!(table, fresh);
    let mut table = fresh.clone();
    assert_eq!(table.keep_typed(typed, Some("failed")), Vec::<String>::new(), "the window changed that row itself");
}
