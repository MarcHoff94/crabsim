//! Order lists in the window (ADR 0044, spec issue 403, T15): new rows filled so that they are
//! orders, what is refused before it is asked for, what of a Source goes when it is given orders and
//! back, its fields, how far it is during a run, and the time each takes on a long list in a large
//! model. No window, as in the other UI tests.

mod common;

use common::{FakeClock, Watched};
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::{Origin, OwnValue, Type};
use crabsim_window::attributes::Form;
use crabsim_window::scenario_table::Named;
use crabsim_window::orders::{attributes_to_give, rows_at, sources_of, InScenarios, Orders, Progress};
use crabsim_window::run_tables::Run;
use crabsim_window::tables::{cells_of, copy, paste, refused, row_with, Cell, Edit, Names, Opened, Row, Selection, TableChange};
use crabsim_window::view::ViewState;
use crabsim_window::workspace::{ModelChange, Refusal, ValueFrom, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn object(name: &str, class: &str, y: i32, attributes: Value) -> Value {
    json!({ "name": name, "class": class, "position": { "x": 0, "y": y }, "attributes": attributes })
}

/// Four Sources of which one works off a list, one makes ten Frames, one is of a class with a list,
/// and one makes MUs without end, and an order list with a column of the MUs' weights.
fn plant() -> Value {
    json!({
        "format_version": 5,
        "classes": [
            { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "weight": { "type": "Float" } } } },
            { "name": "Frame", "parent": "Part" }, { "name": "Door", "parent": "Part", "attributes": { "own_attributes": { "colour": { "type": "String" } } } },
            { "name": "Order gate", "parent": "Source", "attributes": { "interval": "10s", "orders": "Weights" } },
            { "name": "Shift orders", "parent": "Order list", "attributes": { "rows": [["Door", 4, null]] } }],
        "instances": [
            object("In", "Source", 0, json!({ "interval": "1s", "orders": "Orders" })),
            object("Second", "Source", 5, json!({ "interval": "10s", "mu_class": "Frame", "limit": 10 })),
            object("Gate", "Order gate", 10, json!({})),
            object("Endless", "Source", 15, json!({ "interval": "10s" })),
            { "name": "Out", "class": "Drain", "position": { "x": 15, "y": 0 } },
            object("Orders", "Order list", 20, json!({ "rows": [["Frame", 2, null], ["Door", 3, "00:01:00"]] })),
            object("Early", "Shift orders", 25, json!({})),
            object("Weights", "Order list", 30, json!({
                "columns": [{ "name": "Product", "type": "Class<Part>" }, { "name": "Count", "type": "Int" }, { "name": "weight", "type": "Float" }], "row_index": "none",
                "rows": [["Frame", 5, 12.5]] }))],
        "connections": [
            { "from": "In", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "Second", "to": "Out", "exit": 1, "entrance": 2 },
            { "from": "Gate", "to": "Out", "exit": 1, "entrance": 3 }, { "from": "Endless", "to": "Out", "exit": 1, "entrance": 4 }]
    })
}

fn open_with(name: &str, model: &Value) -> (Folder, Workspace) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = Folder(std::env::temp_dir().join(format!("crabsim-ui-orders-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))));
    let _ = std::fs::remove_dir_all(&folder.0);
    std::fs::create_dir_all(&folder.0).unwrap();
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    assert!(workspace.flaws().is_none(), "{:?}", workspace.flaws().map(|flaws| flaws.issues.iter().map(|issue| issue.words()).collect::<Vec<_>>()));
    (folder, workspace)
}

fn open(name: &str) -> (Folder, Workspace) {
    open_with(name, &plant())
}

fn picked_up(workspace: &mut Workspace) {
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
}

fn at(row: usize, column: usize) -> Cell {
    Cell { row, column }
}

fn opened(workspace: &Workspace, list: &str) -> Opened {
    Opened::read(workspace.latest(), list).unwrap()
}

fn orders(workspace: &Workspace, list: &str) -> std::sync::Arc<Orders> {
    opened(workspace, list).orders.unwrap()
}

fn text(text: &str) -> Row {
    Some(OwnValue::Text(text.into()))
}

fn number(number: f64) -> Row {
    Some(OwnValue::Number(number))
}

/// The attributes of an object that the model file sets on it.
fn set_on(workspace: &Workspace, name: &str) -> Value {
    workspace.latest().instances.iter().find(|instance| instance.name == name).unwrap().attributes.to_json()
}

fn form(workspace: &Workspace, name: &str, attribute: &str) -> Form {
    let view = workspace.attributes(name).unwrap().into_iter().find(|view| view.attribute == attribute).unwrap();
    let form = Form::for_attribute(attribute, view.value.as_ref(), &[], &workspace.names_of_instance(name));
    assert!(form.matches(view.value.as_ref()), "{attribute} of {name} waits for nothing");
    form
}

// ---------- The list ----------

#[test]
fn a_list_says_who_works_it_off_and_whose_columns_it_has() {
    let (_folder, workspace) = open("read");
    let read = |list: &str| {
        let opened = opened(&workspace, list);
        let orders = opened.orders.unwrap();
        (opened.columns_from.unwrap(), opened.columns_above, orders.sources.clone(), orders.of_class)
    };
    assert_eq!(read("Orders"), (Origin::BuiltIn, true, vec!["In".to_string()], false));
    assert_eq!(read("Weights"), (Origin::Instance, true, vec!["Gate".to_string()], false), "by its class");
    assert_eq!(read("Early"), (Origin::BuiltIn, true, vec![], false));
    assert_eq!(read("Order list"), (Origin::BuiltIn, true, vec![], true), "crabsim's columns are not set in the class");
    assert_eq!(read("Shift orders"), (Origin::BuiltIn, true, vec![], true));
    assert_eq!(opened(&workspace, "Early").rows_from, Origin::Class("Shift orders".into()));
    assert_eq!(workspace.built_in_of("Shift orders"), Some("Order list"));
    assert_eq!(crabsim_window::help::what_it_is("Shift orders", workspace.built_in_of("Shift orders")), "Shift orders, Order list");
    assert_eq!(crabsim_window::libraries::family(workspace.model(), "Order list"), (Some("Table".to_string()), vec!["Shift orders".to_string()]));
    assert_eq!(crabsim_window::libraries::family(workspace.model(), "Table").1, ["Order list"]);
}

/// Columns of its own come off again, which a plain table's can't.
#[test]
fn a_list_gets_the_columns_every_list_has_back() {
    let (_folder, mut workspace) = open("columns");
    let to_give = |workspace: &Workspace, list: &str| attributes_to_give(workspace.latest(), &orders(workspace, list));
    assert_eq!(to_give(&workspace, "Orders"), [("weight".to_string(), Type::Float), ("colour".to_string(), Type::String)], "of every class an order can be of");
    let table = opened(&workspace, "Orders");
    let mut form = crabsim_window::table_columns::ColumnsForm::of(&table.columns);
    form.add_called("weight", &Type::Float);
    let columns = form.columns(&Names::new(workspace.latest())).unwrap();
    workspace.change_table(&TableChange::Columns { table: "Orders".into(), columns, from: form.from(), rows: None }, false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(opened(&workspace, "Orders").columns_from, Some(Origin::Instance));
    workspace.restore("Orders", "columns", false).unwrap();
    picked_up(&mut workspace);
    assert_eq!((opened(&workspace, "Orders").columns_from, opened(&workspace, "Orders").columns.columns.len()), (Some(Origin::BuiltIn), 3));
}

#[test]
fn a_new_row_is_an_order_at_once() {
    let (_folder, mut workspace) = open("rows");
    let table = opened(&workspace, "Orders");
    let list = table.orders.clone().unwrap();
    let above = table.rows.last();
    let row = |column: usize, value: Row| list.new_row(row_with(&table.columns, column, value), above);
    let is = |product: &str, count: f64| Some(OwnValue::List([text(product), number(count), None].into()));
    assert_eq!(row(0, text("Frame")), is("Frame", 1.0));
    assert_eq!(row(1, number(7.0)), is("Door", 7.0), "of the product above it");
    assert_eq!(list.new_row(row_with(&table.columns, 0, None), None), is("MU", 1.0), "or of what every product is");
    let weights = opened(&workspace, "Weights");
    assert_eq!(weights.orders.as_ref().unwrap().new_row(row_with(&weights.columns, 1, None), None), Some(OwnValue::List([text("Part"), number(1.0), None].into())));
    // The model takes it.
    let edit = Edit { add: Some((2, vec![row(1, number(7.0))])), ..Edit::default() };
    assert_eq!(list.refused(&edit, 2), None);
    workspace.change_table(&TableChange::Rows { table: "Orders".into(), edits: vec![edit], by_entry: None }, false).unwrap();
}

#[test]
fn an_order_without_its_product_or_count_is_refused_before() {
    let (_folder, workspace) = open("refused");
    let list = orders(&workspace, "Orders");
    let set = |column: usize, value: Row| list.refused(&Edit::set(at(0, column), value), 2);
    assert_eq!(set(0, None).unwrap(), "An order needs its Product, the MU class to make. Remove row takes the whole order out");
    assert_eq!(set(1, None).unwrap(), "An order needs its Count, how many MUs to make. Remove row takes the whole order out");
    assert_eq!(set(1, number(-2.0)).unwrap(), "An order is for 0 MUs or more, not -2");
    assert_eq!((set(1, number(0.0)), set(2, None), set(0, text("Door"))), (None, None, None));
    assert_eq!(list.refused(&Edit { remove: vec![0], ..Edit::default() }, 2), None);
}

/// A column a paste doesn't have is filled, a gap in one it has is told.
#[test]
fn a_paste_makes_whole_orders() {
    let (_folder, workspace) = open("paste");
    let table = opened(&workspace, "Orders");
    let list = table.orders.clone().unwrap();
    let names = Names::new(workspace.latest());
    let pasted = |from: Cell, text: &str| {
        let mut edit = paste(&table.rows, &table.columns, Selection::at(from), &cells_of(text), &names).unwrap().edit;
        list.fill_pasted(&mut edit, &table.rows);
        (list.refused(&edit, table.rows.len()), edit.add.map(|(_, rows)| rows).unwrap_or_default())
    };
    let row = |product: &str, count: f64| Some(OwnValue::List([text(product), number(count), None].into()));
    assert_eq!(pasted(at(2, 0), "Frame\nDoor\n"), (None, vec![row("Frame", 1.0), row("Door", 1.0)]), "without counts");
    assert_eq!(pasted(at(2, 0), "Count\n8\n9\n"), (None, vec![row("Door", 8.0), row("Door", 9.0)]), "by the heading, without products");
    assert_eq!(pasted(at(2, 0), "Frame\t4\nDoor\t\nDoor\t\n").0.unwrap(), "An order needs its Count, how many MUs to make: row 4 would have none, and so with 1 more");
    assert_eq!(pasted(at(1, 0), "Frame\t4\nDoor\t5\n"), (None, vec![row("Door", 5.0)]), "over the last row and past it");
}

// ---------- A Source's fields ----------

/// Orders and an MU class with a limit exclude each other, so one takes the other off, in one step
/// of undo.
#[test]
fn a_source_given_orders_gives_up_its_mu_class_and_limit_and_back() {
    let (_folder, mut workspace) = open("given-up");
    let before = set_on(&workspace, "Second");
    workspace.set_attribute("Second", "orders", json!("Early"), false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, "Second"), json!({ "interval": "00:00:10", "orders": "Early" }));
    assert_eq!(sources_of(workspace.latest(), "Early"), ["Second"]);
    workspace.undo(1, false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, "Second"), before, "one step");

    workspace.set_attribute("In", "repeat_orders", json!(true), false).unwrap();
    picked_up(&mut workspace);
    workspace.restore("In", "orders", false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, "In"), json!({ "interval": "00:00:01" }), "nothing is left to repeat");
    workspace.undo(1, false).unwrap();
    picked_up(&mut workspace);
    workspace.set_attribute("In", "mu_class", json!("Door"), false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, "In"), json!({ "interval": "00:00:01", "mu_class": "Door" }));

    // Where its class has the orders, its own MU class goes before them, and comes off again.
    workspace.set_attribute("Gate", "mu_class", json!("Frame"), false).unwrap();
    picked_up(&mut workspace);
    assert!(sources_of(workspace.latest(), "Weights").is_empty());
    workspace.restore("Gate", "mu_class", false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(sources_of(workspace.latest(), "Weights"), ["Gate"]);

    // On a class, and on several at once.
    workspace.set_class_attribute("Order gate", "mu_class", json!("Frame"), false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(workspace.latest().class("Order gate").unwrap().attributes.orders, None);
    workspace.set_attribute_on_all(&["In".to_string(), "Second".to_string(), "Endless".to_string()], "orders", json!("Orders"), false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(sources_of(workspace.latest(), "Orders"), ["In", "Second", "Endless"]);
    assert_eq!(set_on(&workspace, "Second"), json!({ "interval": "00:00:10", "orders": "Orders" }));
}

#[test]
fn a_sources_fields_go_by_its_orders() {
    let (_folder, mut workspace) = open("fields");
    let orders = form(&workspace, "In", "orders");
    let offered: Vec<(&str, &str)> = orders.parts[0].offers.iter().map(|entry| (entry.value.as_str(), entry.says.as_str())).collect();
    assert_eq!(offered, [("Orders", "2 orders"), ("Early", "1 order"), ("Weights", "1 order")]);
    // None takes them off, and it makes what its class says again.
    let mut none = orders.clone();
    none.parts[0].text.clear();
    assert_eq!(none.value(), Ok(Value::Null));
    assert!(!none.matches(Some(&json!("Orders"))));

    let limit = form(&workspace, "In", "limit");
    assert!(limit.shut && limit.decided == Some("by its orders"));
    let class = form(&workspace, "In", "mu_class");
    assert!(!class.shut && class.parts[0].is_empty() && class.decided == Some("by its orders"), "one can still be chosen");
    assert!(!form(&workspace, "In", "repeat_orders").shut);
    let fields = |form: &Form| form.parts.iter().map(|part| part.label.clone()).collect::<Vec<_>>();
    let values = form(&workspace, "Gate", "mu_values");
    assert_eq!((fields(&values), values.plan.is_none()), (vec!["weight".to_string(), "colour".to_string()], true), "of every class its orders can be of, without size and plan");
    let values = form(&workspace, "Second", "mu_values");
    assert_eq!((fields(&values).join(" "), values.plan.is_some()), ("length width booking_point weight".to_string(), true));

    // One without orders.
    assert!(!form(&workspace, "Second", "limit").shut && form(&workspace, "Second", "repeat_orders").shut);
    let none = form(&workspace, "Endless", "orders");
    assert_eq!((none.parts[0].text.as_str(), none.parts[0].empty.as_deref()), ("", Some("none")));
    workspace.restore("In", "orders", false).unwrap();
    picked_up(&mut workspace);
    assert!(!form(&workspace, "In", "limit").shut, "its orders are off");
}

/// A Source's new list has what it makes now as its first order, so nothing changes until the user
/// adds to it.
#[test]
fn a_source_is_given_a_new_order_list_in_one_step() {
    let (_folder, mut workspace) = open("new");
    let list = workspace.add_orders("Second", false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(list, "Order list 1");
    assert_eq!(set_on(&workspace, "Second"), json!({ "interval": "00:00:10", "orders": "Order list 1" }));
    assert_eq!(set_on(&workspace, &list)["rows"], json!([["Frame", 10, null]]));
    let second = workspace.add_orders("Endless", false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, &second)["rows"], json!([["MU", 1, null]]));
    workspace.undo(2, false).unwrap();
    picked_up(&mut workspace);
    assert_eq!(set_on(&workspace, "Second"), json!({ "interval": "00:00:10", "mu_class": "Frame", "limit": 10 }));
    assert!(workspace.latest().instances.iter().all(|instance| instance.name != list));
    assert!(matches!(workspace.add_orders("Nowhere", false), Err(Refusal::Invalid(_))));
    // On an object it comes from its class.
    let from = workspace.attributes("Gate").unwrap().into_iter().find(|view| view.attribute == "orders").unwrap().from;
    assert_eq!(from, ValueFrom::Class("Order gate".into()));
}

/// A scenario's table doesn't offer a limit where orders say how many.
#[test]
fn a_scenario_offers_no_limit_for_a_source_with_orders() {
    let (_folder, workspace) = open("scenario");
    let facts = crabsim_window::scenarios::Facts::new(workspace.latest(), None);
    let offers = |names: &[&str]| facts.whats(&names.iter().map(|name| Named::Object(name.to_string())).collect::<Vec<_>>()).iter().any(|what| what.label() == "limit");
    assert!(!offers(&["In"]) && !offers(&["Gate"]) && offers(&["Second"]) && offers(&["In", "Second"]));
}

// ---------- During a run ----------

#[test]
fn a_run_says_which_order_each_source_is_at() {
    let (_folder, workspace) = open("run");
    let clock = FakeClock::default();
    let mut watched = Watched { session: workspace.session(clock.clone()), clock, view: ViewState::new(workspace.description()) };
    watched.session.start().unwrap();
    let mut progress = |secs: u64| {
        watched.at(secs);
        watched.details();
        let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
        let table = run.find("Orders").unwrap();
        let (list, more) = Progress::of_list(&run, table, 5);
        assert_eq!((list.len(), more), (1, 0));
        assert_eq!(Progress::of_source(&run, 0).as_ref(), list.first(), "the Source's window says the same");
        assert_eq!(Progress::of_source(&run, 1), None);
        let progress = list.into_iter().next().unwrap();
        assert_eq!((progress.source.as_str(), progress.list.as_str()), ("In", "Orders"));
        assert_eq!(rows_at(&run, table), progress.row.map(|row| row as usize).into_iter().collect());
        (progress.at, progress.waits)
    };
    assert_eq!(progress(1).0, "row 1, Frame: 2 of 2 begun");
    assert_eq!(progress(30), ("row 2, Door: 0 of 3 begun".to_string(), Some("Waits for its start at 00:01:00".to_string())));
    assert_eq!(progress(62), ("row 2, Door: 3 of 3 begun".to_string(), None));
    assert_eq!(progress(90), ("row 2, Door: 3 of 3 begun".to_string(), Some("Waits for another order: it has made all there are".to_string())));
}

// ---------- Speed ----------

/// The time each thing takes on a list of 100,000 orders in a model of 3,000 objects, 1,000 of them
/// Sources: what is done on the drawing thread stays within a frame.
/// `cargo test -p crabsim-window --profile ui --test orders -- --nocapture long_list` prints them.
#[test]
fn a_long_list_in_a_large_model_keeps_the_window_smooth() {
    // One short of what a table may have, for the row typed.
    const ROWS: usize = 99_999;
    let mut model = plant();
    let instances = model["instances"].as_array_mut().unwrap();
    instances.extend((0..3_000).map(|at| match at % 3 {
        0 => object(&format!("Gate {at}"), "Order gate", 60 + at, json!({ "orders": "Long" })),
        _ => object(&format!("Press {at}"), "Station", 60 + at, json!({})),
    }));
    let rows: Vec<Value> = (0..ROWS).map(|row| json!([if row % 2 == 0 { "Frame" } else { "Door" }, 1 + row % 40, null])).collect();
    instances.push(object("Long", "Order list", 40, json!({ "rows": rows })));
    let connections = model["connections"].as_array_mut().unwrap();
    connections.extend((0..3_000).step_by(3).enumerate().map(|(place, at)| json!({ "from": format!("Gate {at}"), "to": "Out", "exit": 1, "entrance": 5 + place })));
    let (_folder, mut workspace) = open_with("long", &model);
    let least = |what: &mut dyn FnMut()| {
        let timed = (0..3).map(|_| {
            let from = Instant::now();
            what();
            from.elapsed().as_secs_f64() * 1e3
        });
        timed.fold(f64::MAX, f64::min)
    };
    let open = least(&mut || drop(opened(&workspace, "Long")));
    let table = opened(&workspace, "Long");
    let list = table.orders.clone().unwrap();
    assert_eq!(list.sources.len(), 1_000);
    let frame = least(&mut || drop(std::hint::black_box(table.clone())));
    let typed = Edit { add: Some((ROWS, vec![list.new_row(row_with(&table.columns, 1, number(4.0)), table.rows.last())])), ..Edit::default() };
    let checked = least(&mut || assert_eq!(list.refused(&typed, ROWS).or(refused(&typed, &table.rows, &table.columns, None)), None));
    let everything = copy(&table.rows, &table.columns, Selection { from: at(0, 0), to: at(ROWS - 1, 1) });
    let pasted = least(&mut || {
        let mut pasted = paste(&[], &table.columns, Selection::at(at(0, 0)), &cells_of(&everything), &Names::new(workspace.latest())).unwrap();
        list.fill_pasted(&mut pasted.edit, &[]);
        assert_eq!(list.refused(&pasted.edit, 0), None);
    });
    let fields = least(&mut || drop(workspace.names_of_instance("Gate 0")));
    let saved = |workspace: &mut Workspace, change: &mut dyn FnMut(&mut Workspace)| {
        let from = Instant::now();
        change(workspace);
        let took = from.elapsed().as_secs_f64() * 1e3;
        picked_up(workspace);
        took
    };
    let row = saved(&mut workspace, &mut |workspace| assert_eq!(workspace.change_table(&TableChange::Rows { table: "Long".into(), edits: vec![typed.clone()], by_entry: None }, false).unwrap(), 0));
    let given = saved(&mut workspace, &mut |workspace| workspace.set_attribute("Second", "orders", json!("Long"), false).unwrap());

    let clock = FakeClock::default();
    let mut watched = Watched { session: workspace.session(clock.clone()), clock, view: ViewState::new(workspace.description()) };
    watched.session.start().unwrap();
    watched.at(30);
    watched.details();
    let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
    let find = least(&mut || assert!(run.find("Long").is_some()));
    let id = run.find("Long").unwrap();
    let running = least(&mut || {
        assert_eq!(Progress::of_list(&run, id, 5).1, 996);
        assert!(!rows_at(&run, id).is_empty());
        drop(Progress::of_source(&run, 1));
    });
    println!("opening it {open:.1} ms, each frame of it {frame:.3} ms, during a run {running:.3} ms more, found in the run {find:.1} ms; a row typed checked {checked:.3} ms, 100,000 pasted {pasted:.0} ms; a Source's fields {fields:.1} ms; saved away from the drawing thread: a row {row:.0} ms, a Source's orders {given:.0} ms");
    if !cfg!(debug_assertions) {
        assert!(open < 30.0 && frame < 0.5 && running < 1.0 && checked < 2.0 && fields < 60.0, "the drawing thread waits");
    }
}

/// A scenario can give a Source another list, and its MU class back for orders: who works a list off
/// is said of the scenario then, not of the file.
#[test]
fn who_works_a_list_off_in_a_scenario_is_read_from_the_scenario() {
    let mut plant = plant();
    plant["scenarios"] = json!([
        { "name": "Early shift", "length": "1h", "changes": [{ "objects": ["In", "Second"], "attribute": "orders", "value": "Early" }] },
        { "name": "Slow", "length": "1h", "changes": [{ "objects": ["In"], "attribute": "interval", "value": "5s" }] }
    ]);
    let (_folder, workspace) = open_with("in-scenarios", &plant);
    let model = workspace.latest();
    assert!(InScenarios::any(model));
    let read = InScenarios::of(model);
    assert_eq!(read.in_one("Early shift", "Early").unwrap(), ["In", "Second"]);
    assert_eq!(read.in_one("Early shift", "Orders").unwrap(), [""; 0], "nobody there");
    assert_eq!(read.in_one("Early shift", "Weights"), None, "as in the model");
    assert_eq!(read.in_one("Slow", "Orders"), None);
    assert_eq!(read.others("Orders").count(), 1);
}
