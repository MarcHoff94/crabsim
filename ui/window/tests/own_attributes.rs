//! Attributes of one's own in the window (ADR 0044): declared in a class's window, given a value on
//! each object, watched and set while the model runs, kept at Reset. No window, as in the other
//! UI tests.

mod common;

use common::{FakeClock, Watched};
use crabsim::LiveSession;
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::Type;
use crabsim_window::attributes::Form;
use crabsim_window::inspector::ReadValues;
use crabsim_window::marks::Intervention;
use crabsim_window::own_values::{self, OwnSet};
use crabsim_window::view::ViewState;
use crabsim_window::workspace::{AttributeView, ModelChange, ValueFrom, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Two presses, the second of a class derived from the first's, which declares one more.
fn open(name: &str) -> (Folder, Workspace) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = Folder(std::env::temp_dir().join(format!("crabsim-ui-own-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))));
    let _ = std::fs::remove_dir_all(&folder.0);
    std::fs::create_dir_all(&folder.0).unwrap();
    let model = json!({
        "format_version": 5,
        "enums": { "Shift": ["early", "late"] },
        "classes": [
            { "name": "Press", "parent": "Station", "attributes": { "process_time": "0:05", "own_attributes": {
                "tool_wear": { "type": "Share", "default": "10%" }, "shift": { "type": "Shift" }, "next": { "type": "Object<Press>" }, "operator": { "type": "String" }, "worn": { "type": "Bool" } } } },
            { "name": "Big press", "parent": "Press", "attributes": { "tool_wear": "25%", "own_attributes": { "setup": { "type": "Time", "default": "0:30" } } } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "10" } },
            { "name": "P1", "class": "Press", "position": { "x": 5, "y": 0 }, "attributes": { "tool_wear": "40%" } },
            { "name": "P2", "class": "Big press", "position": { "x": 10, "y": 0 } },
            { "name": "Out", "class": "Drain", "position": { "x": 15, "y": 0 } }],
        "connections": [{ "from": "In", "to": "P1", "exit": 1, "entrance": 1 }, { "from": "P1", "to": "P2", "exit": 1, "entrance": 1 }, { "from": "P2", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "presses.json", "text": model.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("presses.json"));
    (folder, workspace)
}

fn of(values: &[AttributeView], attribute: &str) -> (Option<Value>, ValueFrom) {
    let found = values.iter().find(|view| view.attribute == attribute).unwrap_or_else(|| panic!("no {attribute}"));
    (found.value.clone(), found.from.clone())
}

fn form(workspace: &Workspace, object: &str, attribute: &str) -> Form {
    let values = workspace.attributes(object).unwrap();
    Form::for_attribute(attribute, of(&values, attribute).0.as_ref(), &[], &workspace.names_of_instance(object))
}

// ---------- Before a run ----------

#[test]
fn an_object_has_a_field_of_its_type_for_each_attribute_its_classes_declare() {
    let (_folder, workspace) = open("fields");
    let values = workspace.attributes("P1").unwrap();
    assert_eq!(of(&values, "tool_wear"), (Some(json!("40%")), ValueFrom::Instance));
    assert_eq!(of(&workspace.attributes("P2").unwrap(), "tool_wear"), (Some(json!("25%")), ValueFrom::Class("Big press".into())));
    assert_eq!(of(&values, "worn"), (Some(json!(false)), ValueFrom::Class("Press".into())), "declared without a default");
    assert!(values.iter().all(|view| view.attribute != "own_attributes"), "declared on classes alone");
    for (attribute, kind, about) in [("tool_wear", "Share", "Declared by the class Press"), ("next", "Object<Press>", "Declared by"), ("shift", "Shift", "early, late")] {
        let form = form(&workspace, "P1", attribute);
        assert_eq!(form.label.name, kind);
        assert!(form.label.about.contains(about), "{}", form.label.about);
        assert!(form.matches(of(&values, attribute).0.as_ref()), "{attribute} as read has nothing to apply");
    }
    let next = form(&workspace, "P1", "next");
    let offered: Vec<&str> = next.parts[0].offers.iter().map(|entry| entry.value.as_str()).collect();
    assert_eq!(offered, ["P1", "P2"], "the objects of the class, one derived from it too");
}

#[test]
fn a_value_is_saved_on_the_object_and_restored_and_an_object_can_be_none_again() {
    let (_folder, mut workspace) = open("set");
    let mut wear = form(&workspace, "P2", "tool_wear");
    wear.parts[0].text = "55".into();
    workspace.set_attribute("P2", "tool_wear", wear.value().unwrap(), false).unwrap();
    assert_eq!(of(&workspace.attributes("P2").unwrap(), "tool_wear"), (Some(json!("55%")), ValueFrom::Instance));
    workspace.restore("P2", "tool_wear", false).unwrap();
    assert_eq!(of(&workspace.attributes("P2").unwrap(), "tool_wear").1, ValueFrom::Class("Big press".into()));
    let mut next = form(&workspace, "P1", "next");
    next.parts[0].text = "P2".into();
    workspace.set_attribute("P1", "next", next.value().unwrap(), false).unwrap();
    let mut next = form(&workspace, "P1", "next");
    assert_eq!(next.parts[0].text, "P2");
    next.parts[0].text.clear();
    workspace.set_attribute("P1", "next", next.value().unwrap(), false).unwrap();
    assert_eq!(of(&workspace.attributes("P1").unwrap(), "next").0, Some(json!("")));
}

#[test]
fn a_classs_window_has_rows_for_what_it_declares_and_fields_for_what_it_inherits() {
    let (_folder, mut workspace) = open("class");
    let values = workspace.class_attributes("Big press").unwrap();
    assert_eq!(of(&values, "own_attributes").0, Some(json!({ "setup": { "type": "Time", "default": "00:00:30" } })));
    assert_eq!(of(&values, "tool_wear").0, Some(json!("25%")));
    assert!(values.iter().all(|view| view.attribute != "setup"), "its row has its value");
    // Another one declared there, from the row's fields.
    let mut form = Form::for_attribute("own_attributes", of(&values, "own_attributes").0.as_ref(), &[], &workspace.names_of_class("Big press"));
    let rows = form.entries.as_mut().unwrap();
    rows.add();
    let row = rows.rows.len() - 1;
    (rows.rows[row][0].text, rows.rows[row][1].text) = ("strokes".into(), "Int".into());
    rows.follow(row);
    rows.rows[row][2].text = "3".into();
    workspace.set_class_attribute("Big press", "own_attributes", form.value().unwrap(), false).unwrap();
    assert_eq!(of(&workspace.attributes("P2").unwrap(), "strokes"), (Some(json!(3)), ValueFrom::Class("Big press".into())));
    assert_eq!(of(&workspace.class_attributes("Press").unwrap(), "own_attributes").0.unwrap().as_object().unwrap().len(), 5, "the parent keeps its own");
}

#[test]
fn a_class_made_from_objects_takes_their_own_values_along() {
    let (_folder, mut workspace) = open("make");
    workspace.make_class("P1", "Worn press", false).unwrap();
    assert_eq!(of(&workspace.attributes("P1").unwrap(), "tool_wear"), (Some(json!("40%")), ValueFrom::Class("Worn press".into())));
}

// ---------- During a run ----------

/// A session of the open model, and the view the window makes of it, run to `secs`.
fn run(workspace: &Workspace, secs: u64) -> Watched {
    let model = workspace.description().clone();
    let view = ViewState::new(&model);
    let clock = FakeClock::default();
    let session = LiveSession::new(move || model.build(0), clock.clone());
    let mut watched = Watched { session, clock, view };
    watched.session.start().unwrap();
    watched.at(secs);
    watched.session.halt().unwrap();
    watched.details();
    watched
}

fn now(workspace: &Workspace, watched: &Watched, object: u32) -> Vec<(String, String)> {
    let state = watched.view.full_state().expect("a run after Init");
    own_values::now(workspace.attribute_table(), state, object).into_iter().map(|own| (own.name, own.now)).collect()
}

fn set(workspace: &Workspace, object: usize, name: &str, value: Value) -> Result<OwnSet, String> {
    let configured = workspace.model().resolve(object).unwrap().own(name).map(|own| own.value.clone());
    own_values::set_to(workspace.attribute_table(), name, &value, configured.as_ref())
}

#[test]
fn a_run_shows_what_each_one_is_now_and_the_user_sets_it() {
    let (_folder, workspace) = open("run");
    let mut watched = run(&workspace, 12);
    let words = |found: Vec<(String, String)>| found.into_iter().map(|(name, now)| format!("{name} {now}")).collect::<Vec<_>>();
    assert_eq!(words(now(&workspace, &watched, 1)), ["tool_wear 40%", "shift early", "next no object", "operator no text", "worn false"]);
    assert_eq!(now(&workspace, &watched, 2).last().unwrap(), &("setup".to_string(), "00:00:30".to_string()));
    assert!(now(&workspace, &watched, 0).is_empty(), "a Source has none here");
    for (name, value, is) in [("tool_wear", json!("85%"), "85%"), ("shift", json!("late"), "late"), ("next", json!("P2"), "P2"), ("operator", json!("Ada"), "Ada"), ("worn", json!(true), "true")] {
        let own = set(&workspace, 1, name, value).unwrap();
        assert_eq!(own.words, is, "its mark says the same");
        watched.session.set_object_value(1, own.id, own.to.clone()).unwrap();
        let wall = watched.wall();
        watched.view.intervened(1, Intervention::SetOwn(own), wall);
        watched.details();
        assert_eq!(now(&workspace, &watched, 1).into_iter().find(|(known, _)| known == name).unwrap().1, is);
    }
    // As code leaves a share it added up itself.
    let id = workspace.attribute_table().id("tool_wear").unwrap();
    watched.session.set_object_value(1, id, crabsim::SetTo::Number(0.4 + 0.005 + 0.005 + 1e-16)).unwrap();
    watched.details();
    assert_eq!(now(&workspace, &watched, 1)[0].1, "41%");
    for (name, value, why) in [("tool_wear", json!("quite"), "`quite` isn't"), ("shift", json!("night"), "`night` isn't"), ("next", json!("P9"), "no object `P9`"), ("colour", json!("red"), "no attribute `colour`")] {
        assert!(set(&workspace, 1, name, value).unwrap_err().contains(why), "{name}");
    }
}

/// Reset with "keep changes" saves the last value the user set, unless it is what the model has
/// anyway, and nothing code changed.
#[test]
fn what_the_user_set_is_kept_at_reset() {
    let (_folder, mut workspace) = open("keep");
    let mut watched = run(&workspace, 12);
    for (object, name, value) in [(1, "tool_wear", json!("85%")), (1, "tool_wear", json!("90%")), (2, "tool_wear", json!("70%")), (2, "tool_wear", json!("25%")), (1, "operator", json!("Ada"))] {
        let own = set(&workspace, object as usize, name, value).unwrap();
        watched.session.set_object_value(object, own.id, own.to.clone()).unwrap();
        let wall = watched.wall();
        watched.view.intervened(object, Intervention::SetOwn(own), wall);
    }
    watched.frame();
    let changes = watched.view.changes();
    let described: Vec<String> = changes.iter().map(|change| change.describe()).collect();
    assert_eq!(described, ["P1's operator, Ada", "P1's tool_wear, 90%"]);
    workspace.keep_changes(&changes, false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    let values = workspace.attributes("P1").unwrap();
    assert_eq!((of(&values, "tool_wear").0, of(&values, "operator").0), (Some(json!("90%")), Some(json!("Ada"))));
}

/// The table a run's values are read by is that of the model open now.
#[test]
fn the_table_follows_the_model() {
    let (_folder, mut workspace) = open("table");
    assert_eq!(workspace.attribute_table().kind("strokes"), None);
    workspace.set_class_attribute("Press", "own_attributes", json!({ "strokes": { "type": "Int" } }), false).unwrap_err();
    let mut declared = of(&workspace.class_attributes("Press").unwrap(), "own_attributes").0.unwrap();
    declared["strokes"] = json!({ "type": "Int" });
    workspace.set_class_attribute("Press", "own_attributes", declared, false).unwrap();
    assert!(workspace.check().is_some());
    workspace.apply_pending();
    assert_eq!(workspace.attribute_table().kind("strokes"), Some(&Type::Int));
}

/// On 3,000 objects of a class with attributes of one's own, one of them an object of the model, a
/// window opens well within what a person notices, and what a run has of one costs a frame nothing.
#[test]
fn three_thousand_objects_with_their_own_attributes_cost_a_window_nothing_noticeable() {
    let (folder, _) = open("large");
    let instances: Vec<Value> = (0..3_000).map(|at| json!({ "name": format!("Press {at}"), "class": "Press", "position": { "x": at * 3, "y": 0 }, "attributes": { "tool_wear": "40%", "next": "Press 7" } })).collect();
    let model = json!({ "format_version": 5, "classes": [{ "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "tool_wear": { "type": "Share" }, "next": { "type": "Object<Press>" }, "any": { "type": "Object" } } } }], "instances": instances, "connections": [] });
    Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap().call("write_model", json!({ "path": "large.json", "text": model.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("large.json"));
    let ms = |started: std::time::Instant| started.elapsed().as_secs_f64() * 1e3;
    let least = |what: &mut dyn FnMut()| (0..5).map(|_| { let from = std::time::Instant::now(); what(); ms(from) }).fold(f64::MAX, f64::min);
    let from = std::time::Instant::now();
    workspace.attribute_table();
    let table = ms(from);
    let window = least(&mut || drop(ReadValues::of(&workspace, "Press 2999", "Station")));
    let watched = run(&workspace, 1);
    let frame = least(&mut || assert_eq!(now(&workspace, &watched, 2_999).len(), 3));
    let mut fields = crabsim_window::expecting::Fields::about("Press 2999");
    fields.choose("tool_wear", workspace.model());
    let offered = least(&mut || assert!(crabsim_window::expecting::offered("Press 2999", workspace.model()).iter().any(|entry| entry.value == "tool_wear")));
    println!("the table {table:.2} ms once, a window's values {window:.2} ms, what a run has of one {frame:.4} ms, an expectation's figures {offered:.3} ms");
    if !cfg!(debug_assertions) {
        assert!(table + window < 50.0 && frame < 0.5 && offered < 2.0);
    }
}

/// A window of an object with many of its own opens and reads as quickly as any.
#[test]
fn a_window_reads_every_field_of_an_object() {
    let (_folder, workspace) = open("window");
    let mut window = crabsim_window::inspector::Inspector::new(0);
    window.take(ReadValues::of(&workspace, "P2", "Station"));
    for name in ["tool_wear", "shift", "next", "operator", "worn", "setup"] {
        assert_eq!(window.forms[name].parts.len(), 1, "{name}");
    }
}
