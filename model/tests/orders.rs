//! Order lists in a model file (ADR 0044, spec issue 403): the built-in class `Order list`, a Source
//! working one off, what can be wrong with both, and what crabsim says of such a Source before a run.

use crabsim::tables::EMPTY;
use crabsim::{OccurrenceKind, Recording, SetTo, SimTime, SimulationRun, TableEdit};
use crabsim_model::{load, Model, NewValue, Origin, Renamed, ORDER_LIST};
use serde_json::{json, Value};

const FRAME: f64 = 1.0;
const DOOR: f64 = 2.0;
/// As long as an MU of the built-in class.
const LID: f64 = 0.6;

const IN: usize = 0;
const ORDERS: usize = 3;

/// A Source with an MU every 10 s working off these orders, a Station and a Drain. Each MU class has a
/// length of its own, by which `made` tells them apart, but the lid, which is as the built-in MU is.
fn shop(rows: Value) -> Value {
    json!({
        "format_version": 5,
        "classes": [
            { "name": "Frame", "parent": "MU", "attributes": { "length": FRAME, "own_attributes": { "weight": { "type": "Float", "default": 5 }, "due": { "type": "Time" } } } },
            { "name": "Big frame", "parent": "Frame", "attributes": { "length": 3 } },
            { "name": "Door", "parent": "MU", "attributes": { "length": DOOR } },
            { "name": "Lid", "parent": "MU" }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10s", "orders": "Orders" } },
            { "name": "Press", "class": "Station", "attributes": { "process_time": "1s" } },
            { "name": "Out", "class": "Drain" },
            { "name": "Orders", "class": "Order list", "attributes": { "rows": rows } }
        ],
        "connections": [
            { "from": "In", "to": "Press", "exit": 1, "entrance": 1 },
            { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }
        ]
    })
}

/// The file with these attributes added to the instance at `index`, `null` taking one out.
fn with(mut file: Value, index: usize, attributes: Value) -> Value {
    let own = file["instances"][index]["attributes"].as_object_mut().unwrap();
    for (name, value) in attributes.as_object().unwrap() {
        if value.is_null() {
            own.remove(name);
        } else {
            own.insert(name.clone(), value.clone());
        }
    }
    file
}

fn model(file: &Value) -> Model {
    load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn problems(file: &Value) -> Vec<String> {
    load(&file.to_string()).err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn warnings(file: &Value) -> Vec<String> {
    model(file).warnings().iter().map(|warning| format!("{}: {}", warning.pointer, warning.message)).collect()
}

/// When the run made MUs, in seconds, and how long each is.
fn created(model: &Model, occurrences: Vec<crabsim::Occurrence>) -> Vec<(u64, f64)> {
    let kinds = model.to_description().mu_kinds().to_vec();
    let created = occurrences.into_iter().filter_map(|occurrence| match occurrence.kind {
        OccurrenceKind::MuCreated { kind, .. } => Some((occurrence.time.as_secs(), kinds[kind as usize].length)),
        _ => None,
    });
    created.collect()
}

fn begun(model: &Model) -> SimulationRun {
    let mut run = model.to_description().build(0);
    run.set_recording(Recording::ALL);
    run
}

fn made(file: &Value, until: u64) -> Vec<(u64, f64)> {
    let model = model(file);
    let mut run = begun(&model);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(until)).unwrap());
    created(&model, occurrences)
}

#[test]
fn a_source_works_its_orders_off_in_order_and_stops() {
    let file = shop(json!([["Frame", 2, null], ["Door", 1, null], ["MU", 0, null], ["Lid", 1, null]]));
    assert_eq!(made(&file, 1_000), [(0, FRAME), (10, FRAME), (20, DOOR), (30, LID)]);
}

#[test]
fn an_order_waits_for_its_start_and_one_in_the_past_begins_at_once() {
    let file = shop(json!([["Frame", 2, "5s"], ["Door", 1, "10s"], ["Lid", 1, "0:01:00"]]));
    assert_eq!(made(&file, 1_000), [(5, FRAME), (15, FRAME), (25, DOOR), (60, LID)]);
}

#[test]
fn orders_repeat_and_an_empty_list_makes_nothing() {
    let file = shop(json!([["Frame", 1, null], ["Door", 1, null]]));
    assert_eq!(made(&with(file.clone(), IN, json!({ "repeat_orders": true })), 35), [(0, FRAME), (10, DOOR), (20, FRAME), (30, DOOR)]);
    for attributes in [json!({ "rows": [] }), json!({ "rows": null })] {
        let empty = with(file.clone(), ORDERS, attributes);
        assert_eq!(made(&empty, 1_000), []);
        assert_eq!(made(&with(empty, IN, json!({ "repeat_orders": true })), 1_000), []);
    }
}

#[test]
fn an_order_added_during_a_run_may_be_of_a_class_no_row_names() {
    let file = shop(json!([["Frame", 1, null]]));
    let model = model(&file);
    let mut run = begun(&model);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(95)).unwrap());
    // Classes by their ids: the built-in ones first, then the model's own.
    let door = crabsim_model::BUILT_IN_CLASSES.len() as f64 + 2.0;
    run.edit_table(0, &TableEdit::Append([door, 2.0, EMPTY].map(SetTo::Number).to_vec())).unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(1_000)).unwrap());
    assert_eq!(created(&model, occurrences), [(0, FRAME), (95, DOOR), (105, DOOR)]);
}

#[test]
fn columns_headed_like_attributes_give_them_to_the_mus() {
    let columns = json!([
        { "name": "Product", "type": "Class<MU>" }, { "name": "Count", "type": "Int" },
        { "name": "weight", "type": "Float" }, { "name": "due", "type": "Time" }, { "name": "Customer", "type": "String" }
    ]);
    let file = with(shop(json!([["Frame", 1, 20, "8h", "Miller"], ["Frame", 1, null, null, null]])), ORDERS, json!({ "columns": columns }));
    // Heavy frames, and those due late, take their time.
    let file = with(file, 1, json!({ "process_time": { "rules": ["when mu.weight > 10 and mu.due = 8h then 7s"], "default": "1s" } }));
    let file = with(file, IN, json!({ "mu_values": { "weight": 11 } }));
    let mut run = begun(&model(&file));
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(100)).unwrap();
    assert_eq!(run.state().objects[1].statistics.time_busy, SimTime::from_secs(8));
    assert!(warnings(&file).is_empty(), "{:?}", warnings(&file));
}

#[test]
fn a_class_alike_the_built_in_mu_keeps_its_own_mus() {
    let mut file = shop(json!([["Lid", 2, null], ["MU", 1, null], ["Big frame", 1, null]]));
    file["instances"][1]["attributes"]["process_time"] = json!({ "rules": ["when class = Lid then 3s", "when class = Frame then 5s"], "default": "1s" });
    let mut run = begun(&model(&file));
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(100)).unwrap();
    assert_eq!(run.state().objects[1].statistics.time_busy, SimTime::from_secs(3 + 3 + 1 + 5));
}

#[test]
fn an_order_list_is_a_table_with_columns_of_its_own() {
    let mut file = shop(json!([["Frame", 2, "8h"]]));
    // Two orders of one product: rows are found by number.
    file["instances"][ORDERS]["attributes"]["rows"].as_array_mut().unwrap().push(json!(["Frame", 3, null]));
    let model = model(&file);
    let resolved = model.resolve(ORDERS).unwrap();
    assert_eq!(resolved.built_in, "Table");
    assert_eq!(resolved.origin(crabsim_model::Attribute::Columns), &Origin::Class(ORDER_LIST.into()));
    assert!(model.is_table_class(ORDER_LIST) && model.is_order_list(ORDER_LIST) && !model.is_order_list("Table"));
    // Nothing of the class is written to the file.
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["instances"][ORDERS]["attributes"], json!({ "rows": [["Frame", 2, "08:00:00"], ["Frame", 3, null]] }));
    assert_eq!(saved["instances"][IN]["attributes"], json!({ "interval": "00:00:10", "orders": "Orders" }));
}

#[test]
fn a_line_reads_an_order_list_and_an_object_attribute_holds_one() {
    let mut file = shop(json!([["Frame", 2, null]]));
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Worker", "parent": "Station", "attributes": { "own_attributes": { "list": { "type": "Object<Order list>" }, "table": { "type": "Object<Table>" } } } }));
    file["instances"][1]["class"] = json!("Worker");
    let read = with(file.clone(), 1, json!({ "list": "Orders", "table": "Orders", "process_time": { "rules": ["when Orders[Count, #1] > 1 then 4s"], "default": "1s" } }));
    let mut run = begun(&model(&read));
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(100)).unwrap();
    assert_eq!(run.state().objects[1].statistics.time_busy, SimTime::from_secs(8));
    assert_eq!(problems(&with(file, 1, json!({ "list": "In" }))), ["/instances/1/attributes/list: `In` is of class `Source`, not an Object<Order list>"]);
}

#[test]
fn a_class_derived_from_order_list_gives_its_columns_and_rows() {
    let mut file = shop(json!(null));
    let columns = json!([{ "name": "Count", "type": "Int" }, { "name": "Product", "type": "Class<Frame>" }]);
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Frame orders", "parent": "Order list", "attributes": { "columns": columns, "rows": [[2, "Big frame"]] } }));
    file["instances"][ORDERS] = json!({ "name": "Orders", "class": "Frame orders" });
    assert_eq!(made(&file, 100), [(0, 3.0), (10, 3.0)]);
    // The model's own values for the built-in class hold for each of its instances.
    let mut refined = shop(json!(null));
    refined["instances"][ORDERS] = json!({ "name": "Orders", "class": "Order list" });
    refined["classes"].as_array_mut().unwrap().push(json!({ "name": "Order list", "attributes": { "rows": [["Door", 1, null]] } }));
    assert_eq!(made(&refined, 100), [(0, DOOR)]);
    file["classes"][4]["attributes"]["rows"] = json!([[2, "Door"]]);
    assert_eq!(problems(&file), ["/classes/4/attributes/rows/0/1: `Door` is not `Frame` or a class derived from it"]);
}

#[test]
fn orders_need_an_order_list_and_take_the_place_of_the_class_and_limit() {
    let file = shop(json!([["Frame", 2, null]]));
    let source = |attributes: Value| problems(&with(file.clone(), IN, attributes));
    assert_eq!(source(json!({ "orders": "Order" })), ["/instances/0/attributes/orders: there is no object `Order`: did you mean `Orders`?"]);
    assert_eq!(source(json!({ "orders": "Press" })), ["/instances/0/attributes/orders: `Press` is of class `Station`, not an Object<Order list>"]);
    assert_eq!(source(json!({ "orders": "" })), ["/instances/0/attributes/orders: `orders` names an order list: leave it out for a Source that makes MUs of its `mu_class`"]);
    assert_eq!(
        source(json!({ "mu_class": "Frame", "limit": 5 })),
        ["/instances/0/attributes/limit: its `orders` say how many MUs it makes: leave out `limit`, or `orders`", "/instances/0/attributes/mu_class: its `orders` say which MU classes it makes: leave out `mu_class`, or `orders`"]
    );
    assert_eq!(
        source(json!({ "mu_values": { "length": 1 } })),
        ["/instances/0/attributes/mu_values/length: its MUs are its orders', each with the `length` of its class: leave it out here, or give the classes theirs"]
    );
    assert_eq!(source(json!({ "mu_values": { "colour": 1 } })), ["/instances/0/attributes/mu_values/colour: no MU class its orders can be of has an attribute `colour`"]);
    assert_eq!(problems(&with(file, 1, json!({ "orders": "Orders" }))), ["/instances/1/attributes/orders: a Station has no attribute `orders`"]);
}

#[test]
fn the_nearer_of_orders_and_mu_class_counts() {
    let by_class = |class: Value, own: Value| {
        let mut file = shop(json!([["Frame", 1, null]]));
        file["classes"].as_array_mut().unwrap().push(json!({ "name": "Feeder", "parent": "Source", "attributes": class }));
        file["instances"][IN]["class"] = json!("Feeder");
        with(with(file, IN, json!({ "orders": null })), IN, own)
    };
    // An instance with orders of its own leaves its class's MU class and limit aside, and the other way
    // round.
    let orders = by_class(json!({ "mu_class": "Door", "limit": 2 }), json!({ "orders": "Orders" }));
    assert_eq!(made(&orders, 100), [(0, FRAME)]);
    let resolved = model(&orders).resolve(IN).unwrap();
    assert_eq!((resolved.attributes.mu_class.clone(), resolved.attributes.limit), (None, None));
    let one_class = by_class(json!({ "orders": "Orders", "repeat_orders": true }), json!({ "mu_class": "Door", "limit": 2 }));
    assert_eq!(made(&one_class, 100), [(0, DOOR), (10, DOOR)]);
    assert_eq!(model(&one_class).resolve(IN).unwrap().attributes.orders, None);
    // A limit alone doesn't say what to make instead.
    assert_eq!(
        problems(&by_class(json!({ "orders": "Orders" }), json!({ "limit": 2 }))),
        ["/instances/0/attributes/limit: it works off the order list `Orders`, which its class gives it and says how many MUs it makes: leave out `limit`, or give it a `mu_class` to make instead"]
    );
}

#[test]
fn an_order_list_needs_its_columns_and_whole_orders() {
    let file = shop(json!([["Frame", 2, null]]));
    let columns = |columns: Value| problems(&with(file.clone(), ORDERS, json!({ "columns": columns, "rows": [] })));
    assert_eq!(
        columns(json!([{ "name": "Produkt", "type": "Class<MU>" }, { "name": "Count", "type": "Float" }])),
        [
            "/instances/3/attributes/columns: an order list needs a column named `Product` of type Class<MU>, the MU class of each order's MUs (is it `Produkt`?)",
            "/instances/3/attributes/columns/1/type: an order list's `Count` is of type Int, how many MUs each order is for, and this one is a Float"
        ]
    );
    assert_eq!(
        columns(json!([{ "name": "Product", "type": "Class<Station>" }, { "name": "Count", "type": "Int" }, { "name": "Start", "type": "String" }, { "name": "weight", "type": "Int" }])).len(),
        3
    );
    let rows = |rows: Value| problems(&with(file.clone(), ORDERS, json!({ "rows": rows })));
    assert_eq!(
        rows(json!([[null, 1, null], ["Frame", null, null], ["Frame", -1, null], ["Press", 1, null]])),
        [
            "/instances/3/attributes/rows/0/0: this order has no `Product`, the MU class to make, so a Source would wait at it for good",
            "/instances/3/attributes/rows/1/1: this order has no `Count`, how many to make, so a Source would wait at it for good",
            "/instances/3/attributes/rows/2/1: an order is for 0 MUs or more, not -1",
            "/instances/3/attributes/rows/3/0: there is no class `Press`"
        ]
    );
    let many: Vec<Value> = (0..30).map(|_| json!(["Frame", null, null])).collect();
    assert_eq!(rows(json!(many)).len(), 20);
}

#[test]
fn columns_that_give_the_mus_nothing_are_warned_about() {
    let columns = json!([{ "name": "Product", "type": "Class<MU>" }, { "name": "Count", "type": "Int" }, { "name": "wieght", "type": "Float" }, { "name": "length", "type": "Length" }, { "name": "weight", "type": "Float" }]);
    let file = with(shop(json!([["Door", 1, null, null, 3], ["Door", 1, null, null, 3], ["Frame", 1, null, null, 3]])), ORDERS, json!({ "columns": columns }));
    assert_eq!(
        warnings(&file),
        [
            "/instances/3/attributes/columns/2: column `wieght` gives the MUs nothing: did you mean `weight`?",
            "/instances/3/attributes/columns/3: column `length` gives the MUs nothing: an order's MUs have the `length` of their class, and a column gives them attributes of your own only",
            "/instances/3/attributes/rows/0/4: row 1 gives `weight`, which MU class `Door` doesn't have, so its MUs get nothing"
        ]
    );
    let repeats = with(shop(json!([])), IN, json!({ "orders": null, "repeat_orders": true }));
    assert_eq!(warnings(&repeats), ["/instances/0/attributes/repeat_orders: it has no `orders` to repeat: `repeat_orders` begins an order list again after its last order"]);
}

#[test]
fn a_source_without_an_interval_ends_with_its_orders_unless_they_repeat() {
    let mut file = with(shop(json!([["Frame", 3, null]])), IN, json!({ "interval": null }));
    file["instances"][1]["attributes"]["process_time"] = json!("0s");
    assert_eq!(made(&file, 100).len(), 3);
    let found = problems(&with(file, IN, json!({ "repeat_orders": true })));
    assert!(found.len() == 1 && found[0].contains("it would create MUs forever"), "{found:#?}");
}

#[test]
fn renaming_reaches_orders_and_their_products() {
    let mut file = shop(json!([["Frame", 2, null], ["Door", 1, null]]));
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Class, "Frame", "Gate").is_empty());
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Instance, "Orders", "Week 1").is_empty());
    assert_eq!(file["instances"][ORDERS]["attributes"]["rows"], json!([["Gate", 2, null], ["Door", 1, null]]));
    assert_eq!(file["instances"][IN]["attributes"]["orders"], "Week 1");
    assert!(problems(&file).is_empty(), "{:?}", problems(&file));
}

#[test]
fn a_scenario_changes_no_limit_of_a_source_with_orders() {
    let scenario = |row: Value| {
        let mut file = shop(json!([["Frame", 2, null]]));
        file["instances"].as_array_mut().unwrap().push(json!({ "name": "Other", "class": "Source", "attributes": { "interval": "10s", "limit": 5 } }));
        file["connections"].as_array_mut().unwrap().push(json!({ "from": "Other", "to": "Press", "exit": 1, "entrance": 2 }));
        file["scenarios"] = json!([{ "name": "Few", "length": "1h", "changes": [row] }]);
        file
    };
    let all = model(&scenario(json!({ "all": true, "attribute": "limit", "value": 1 })));
    assert!(all.scenarios[0].changes.iter().all(|change| change.value == NewValue::Count(1)));
    let few = all.in_scenario("Few").unwrap().unwrap().model;
    assert_eq!((few.instances[IN].attributes.limit, few.instances[4].attributes.limit), (None, Some(1)));
    let named = model(&scenario(json!({ "objects": ["In"], "attribute": "limit", "value": 1 })));
    let found: Vec<String> = named.scenario_problems().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect();
    assert_eq!(found, ["/scenarios/0/changes/0/objects/0: `In` has no `limit` to change: it works off the order list `Orders`, which says how many MUs it makes"]);
}

/// The shop with a second Source of its own MU class and limit, a list for December, and one scenario
/// of these rows.
fn december(rows: Value) -> Value {
    let mut file = shop(json!([["Frame", 2, null]]));
    let instances = file["instances"].as_array_mut().unwrap();
    instances.push(json!({ "name": "Other", "class": "Source", "attributes": { "interval": "10s", "limit": 5, "mu_class": "Lid" } }));
    instances.push(json!({ "name": "Orders December", "class": "Order list", "attributes": { "rows": [["Door", 4, null]] } }));
    file["connections"].as_array_mut().unwrap().push(json!({ "from": "Other", "to": "Press", "exit": 1, "entrance": 2 }));
    file["scenarios"] = json!([{ "name": "December", "length": "1h", "changes": rows }]);
    file
}

fn scenario_problems(file: &Value) -> Vec<String> {
    model(file).scenario_problems().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

#[test]
fn a_scenario_gives_sources_other_orders() {
    let row = |which: Value, value: &str| {
        let mut row = which;
        row["attribute"] = json!("orders");
        row["value"] = json!(value);
        row
    };
    let file = december(json!([row(json!({ "classes": ["Source"] }), "Orders December")]));
    let all = model(&file);
    assert_eq!(all.scenarios[0].changes[0].value, NewValue::Object("Orders December".into()));
    assert_eq!(serde_json::from_str::<Value>(&all.save()).unwrap()["scenarios"][0]["changes"], file["scenarios"][0]["changes"]);
    let inside = all.in_scenario("December").unwrap().unwrap();
    assert_eq!(inside.changed, [vec![IN, 4]]);
    // The other Source's own MU class and limit make way for the orders.
    for source in [IN, 4] {
        let has = inside.model.resolve(source).unwrap().attributes;
        assert_eq!((has.orders.as_deref(), has.mu_class, has.limit), (Some("Orders December"), None, None));
        assert_eq!(inside.model.makes(source).into_iter().map(|made| made.class).collect::<Vec<_>>(), ["Door"]);
    }
    let mut run = begun(&inside.model);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(600)).unwrap());
    let created = created(&inside.model, occurrences);
    assert_eq!((created.len(), created.iter().all(|(_, length)| *length == DOOR)), (8, true));
    // The model itself still makes what it did.
    assert_eq!(all.resolve(4).unwrap().attributes.limit, Some(5));

    // A limit an earlier row gave goes too, and a later one passes over what then has orders.
    let limit = json!({ "all": true, "attribute": "limit", "value": 1 });
    let other = row(json!({ "objects": ["Other"] }), "Orders December");
    assert_eq!(scenario_problems(&december(json!([limit, other]))), Vec::<String>::new());
    assert_eq!(scenario_problems(&december(json!([other, limit]))), ["/scenarios/0/changes/1: it reaches no object with `limit`"]);

    // A class whose MU class and limit every Source has gives way with them.
    let mut classed = december(json!([other]));
    classed["classes"].as_array_mut().unwrap().push(json!({ "name": "Gate", "parent": "Source", "attributes": { "mu_class": "Lid", "limit": 5 } }));
    classed["instances"][4] = json!({ "name": "Other", "class": "Gate", "attributes": { "interval": "10s" } });
    classed["scenarios"][0]["changes"] = json!([row(json!({ "classes": ["Gate"] }), "Orders December")]);
    let inside = model(&classed).in_scenario("December").unwrap().unwrap().model;
    assert_eq!(inside.resolve(4).unwrap().attributes.orders.as_deref(), Some("Orders December"));
    assert_eq!(inside.resolve_class("Gate").unwrap().attributes.limit, None);
}

#[test]
fn a_scenario_gives_sources_another_mu_class() {
    let makes = |which: Value, value: &str| {
        let mut row = which;
        row["attribute"] = json!("mu_class");
        row["value"] = json!(value);
        row
    };
    let has = |rows: Value, source: usize| {
        let file = december(rows);
        let has = model(&file).in_scenario("December").unwrap().unwrap_or_else(|problems| panic!("{problems:#?}")).model.resolve(source).unwrap().attributes;
        (has.mu_class, has.orders, has.limit)
    };
    let (frame, december_orders) = (Some("Frame".to_string()), Some("Orders December".to_string()));
    let all = makes(json!({ "classes": ["Source"] }), "Frame");
    // The Source with orders makes the class instead of them, and the other keeps its limit.
    assert_eq!(has(json!([all]), IN), (frame.clone(), None, None));
    assert_eq!(has(json!([all]), 4), (frame.clone(), None, Some(5)));
    let file = december(json!([all]));
    let whole = model(&file);
    assert_eq!(whole.scenarios[0].changes[0].value, NewValue::Class("Frame".into()));
    assert_eq!(serde_json::from_str::<Value>(&whole.save()).unwrap()["scenarios"][0]["changes"], file["scenarios"][0]["changes"]);
    let inside = whole.in_scenario("December").unwrap().unwrap().model;
    let mut run = begun(&inside);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(100)).unwrap());
    assert!(created(&inside, occurrences).iter().all(|(_, length)| *length == FRAME));

    // Orders and an MU class take each other's place, the later row's holding, and the limit beside
    // them is what it would be without the orders.
    let orders = json!({ "all": true, "attribute": "orders", "value": "Orders December" });
    let limit = |which: Value, value: u64| {
        let mut row = which;
        row["attribute"] = json!("limit");
        row["value"] = json!(value);
        row
    };
    let other = json!({ "objects": ["Other"] });
    assert_eq!(has(json!([orders, makes(other.clone(), "Frame")]), 4), (frame.clone(), None, Some(5)));
    assert_eq!(has(json!([orders, makes(other.clone(), "Frame")]), IN), (None, december_orders.clone(), None));
    assert_eq!(has(json!([makes(other.clone(), "Frame"), orders]), 4), (None, december_orders, None));
    assert_eq!(has(json!([limit(other.clone(), 9), orders, makes(other.clone(), "Frame")]), 4), (frame.clone(), None, Some(9)));
    assert_eq!(has(json!([orders, makes(other.clone(), "Frame"), limit(other.clone(), 9)]), 4), (frame.clone(), None, Some(9)));
    // One inherited too.
    let mut classed = december(json!([orders, makes(other.clone(), "Frame")]));
    classed["classes"].as_array_mut().unwrap().push(json!({ "name": "Gate", "parent": "Source", "attributes": { "mu_class": "Lid", "limit": 5 } }));
    classed["instances"][4] = json!({ "name": "Other", "class": "Gate", "attributes": { "interval": "10s" } });
    let inside = model(&classed).in_scenario("December").unwrap().unwrap().model;
    assert_eq!(inside.resolve(4).unwrap().attributes.limit, Some(5));

    // What the Source gives its MUs has to be the new class's.
    let mut wrong = december(json!([makes(other, "Lid")]));
    wrong["instances"][4]["attributes"]["mu_class"] = json!("Frame");
    wrong["instances"][4]["attributes"]["mu_values"] = json!({ "weight": 3 });
    let found = scenario_problems(&wrong);
    assert!(found.len() == 1 && found[0].starts_with("/scenarios/0/changes/0: the model can't run with this value at `Other`: "), "{found:#?}");
}

#[test]
fn renaming_an_mu_class_reaches_the_scenarios_giving_it() {
    let mut file = december(json!([{ "objects": ["Other"], "attribute": "mu_class", "value": "Frame" }]));
    let mut held = model(&file);
    held.rename_class("Frame", "Metal/Frame");
    assert_eq!(held.scenarios[0].changes[0].value, NewValue::Class("Metal/Frame".into()));
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Class, "Frame", "Metal/Frame").is_empty());
    assert_eq!(file["scenarios"][0]["changes"][0]["value"], "Metal/Frame");
    let before = file.clone();
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Metal", "class": "Drain" }));
    crabsim_model::rename_in_file(&mut file, Renamed::Instance, "Metal", "Steel");
    assert_eq!(file["scenarios"], before["scenarios"]);
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Folder, "Metal", "Steel").is_empty());
    assert_eq!(file["scenarios"][0]["changes"][0]["value"], "Steel/Frame");
}

#[test]
fn a_scenario_s_orders_that_can_t_be_are_a_problem_at_the_row() {
    let told = |which: &str, value: &str| scenario_problems(&december(json!([{ "objects": [which], "attribute": "orders", "value": value }])));
    assert_eq!(told("In", "Orders Decembre"), ["/scenarios/0/changes/0/value: there is no object `Orders Decembre`: did you mean `Orders December`?"]);
    assert_eq!(told("In", "Press"), ["/scenarios/0/changes/0/value: `Press` is of class `Station`, not an Object<Order list>"]);
    assert_eq!(told("Press", "Orders December"), ["/scenarios/0/changes/0/objects/0: `Press` has no `orders`: a Station hasn't one"]);
    // What is wrong whatever the model holds is the file's problem.
    let wrong = |value: Value| problems(&december(json!([{ "objects": ["In"], "attribute": "orders", "value": value }])));
    assert_eq!(wrong(json!("")), ["/scenarios/0/changes/0/value: `orders` needs the name of an order list, such as \"Orders December\""]);
    assert_eq!(wrong(json!(3)), ["/scenarios/0/changes/0/value: 3 is not a value for `orders`: write the name of an order list, such as \"Orders December\""]);
    // The Source gives its MUs a length, which only a class's orders can't take.
    let mut file = december(json!([{ "objects": ["Other"], "attribute": "orders", "value": "Orders December" }]));
    file["instances"][4]["attributes"]["mu_values"] = json!({ "length": 1 });
    let found = scenario_problems(&file);
    assert!(found.len() == 1 && found[0].starts_with("/scenarios/0/changes/0: the model can't run with this value at `Other`: "), "{found:#?}");
}

#[test]
fn renaming_an_order_list_reaches_the_scenarios_naming_it() {
    let row = json!([{ "objects": ["In"], "attribute": "orders", "value": "Orders December" }]);
    let mut file = december(row.clone());
    file["requests"] = json!([{ "id": "r1", "reason": "more work", "agent": "claude", "scenarios": [{ "name": "More", "changes": row }] }]);
    // A class of the same name is another thing.
    let before = file.clone();
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Class, "Orders December", "Gone").is_empty());
    assert_eq!(file, before);
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Instance, "Orders December", "Week 50").is_empty());
    assert_eq!(file["scenarios"][0]["changes"][0]["value"], "Week 50");
    assert_eq!(file["requests"][0]["scenarios"][0]["changes"][0]["value"], "Week 50");
    assert!(scenario_problems(&file).is_empty());
}

#[test]
fn the_mix_reaching_a_station_is_the_orders() {
    let file = shop(json!([["Frame", 30, null], ["Door", 60, null], ["Frame", 10, null], ["Lid", 0, null]]));
    let reaching = model(&file).mix_reaching("Press");
    assert!(reaching.settled);
    assert_eq!(reaching.mix.iter().map(|(class, rate)| (class.as_str(), rate.round())).collect::<Vec<_>>(), [("Frame", 144.0), ("Door", 216.0)]);
    // A start leaves the rate to the run, and a list without orders everything.
    assert!(reaching.open_orders.is_empty());
    for rows in [json!([["Frame", 1, "1h"]]), json!([])] {
        let open = model(&with(file.clone(), ORDERS, json!({ "rows": rows }))).mix_reaching("Press");
        assert_eq!((open.settled, open.open_orders), (false, vec!["In".to_string()]), "{rows}");
    }
}

#[test]
fn each_product_s_way_is_looked_at_before_a_run() {
    let mut file = shop(json!([["Lid", 1, null], ["Door", 1, null]]));
    // A door is longer than this belt.
    file["instances"][1] = json!({ "name": "Press", "class": "Conveyor", "attributes": { "path": [{ "straight": 1.5 }] } });
    let found = warnings(&file);
    assert!(found.len() == 1 && found[0].contains("of MU class `Door` are 2 m long"), "{found:#?}");
    let made = model(&file).makes(IN);
    assert_eq!(made.iter().map(|made| (made.class.as_str(), made.share)).collect::<Vec<_>>(), [("Lid", 0.5), ("Door", 0.5)]);
}
