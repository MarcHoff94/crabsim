//! A scenario's rows written again with classes before their objects, as a table shows them (ADR
//! 0044, spec issue 403, T16): the same values for every object and class, in fewer surprises.

use crabsim::{Capacity, SimTime};
use crabsim_model::{Attributes, ChangedValue, Changeable, Except, Model, NewValue, OwnValue};
use serde_json::{json, Value};

/// Presses of two classes, one below the other, two Stations of neither, and two Sources, one with
/// orders. Times are whole enough that no percentage below rounds one.
fn file(rows: Value) -> Value {
    json!({
        "format_version": 5,
        "classes": [
            { "name": "Frame", "parent": "MU" },
            { "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "wear": { "type": "Float", "default": 1000 } }, "process_time": "100000s", "failures": [
                { "name": "Jam", "availability": 0.9, "repair_time": { "constant": "100000s" } },
                { "name": "Tool", "repair_time": { "constant": "200000s" }, "time_between_failures": { "constant": "900000s" } }
            ] } },
            { "name": "Big press", "parent": "Press", "attributes": { "process_time": "300000s", "wear": 3000 } },
            { "name": "Oven", "parent": "Station" }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60s", "limit": 7 } },
            { "name": "Ordered", "class": "Source", "attributes": { "interval": "60s", "orders": "November" } },
            { "name": "P1", "class": "Press" },
            { "name": "P2", "class": "Press", "attributes": { "process_time": "500000s" } },
            { "name": "B1", "class": "Big press" },
            { "name": "B2", "class": "Big press" },
            { "name": "O1", "class": "Oven", "attributes": { "process_time": "700000s" } },
            { "name": "Out", "class": "Drain" },
            { "name": "November", "class": "Order list", "attributes": { "rows": [["MU", 3, null]] } },
            { "name": "December", "class": "Order list", "attributes": { "rows": [["MU", 9, null]] } }
        ],
        "connections": [
            { "from": "In", "to": "P1", "exit": 1, "entrance": 1 },
            { "from": "Ordered", "to": "P1", "exit": 1, "entrance": 2 },
            { "from": "P1", "to": "P2", "exit": 1, "entrance": 1 },
            { "from": "P2", "to": "B1", "exit": 1, "entrance": 1 },
            { "from": "B1", "to": "B2", "exit": 1, "entrance": 1 },
            { "from": "B2", "to": "O1", "exit": 1, "entrance": 1 },
            { "from": "O1", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "scenarios": [{ "name": "Test", "changes": rows }]
    })
}

fn load(rows: Value) -> Model {
    crabsim_model::load(&file(rows).to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// Every object's and class's values in the scenario of these rows, or `None` when it can't run.
fn values(model: &Model, rows: &[ChangedValue]) -> Option<Vec<Attributes>> {
    let mut model = model.clone();
    model.scenarios[0].changes = rows.to_vec();
    let inside = model.in_scenario("Test").unwrap().ok()?.model;
    let objects = (0..inside.instances.len()).map(|index| inside.resolve(index).unwrap().attributes);
    Some(objects.chain(inside.classes.iter().map(|class| inside.resolve_class(&class.name).unwrap().attributes)).collect())
}

/// The rows as a file holds them.
fn written(model: &Model, rows: Vec<ChangedValue>) -> Value {
    let mut model = model.clone();
    model.scenarios[0].changes = rows;
    serde_json::from_str::<Value>(&model.save())
        .unwrap()["scenarios"][0]["changes"]
        .take()
}

/// What the rows become, having the same effect.
fn in_order(rows: Value) -> Value {
    let model = load(rows);
    let rows = &model.scenarios[0].changes;
    let now = model.classes_first(rows).expect("they can be written so");
    let before = values(&model, rows);
    assert!(before.is_some() && before == values(&model, &now), "{now:#?}");
    assert_eq!(model.classes_first(&now).as_ref(), Some(&now), "they are in order now");
    written(&model, now)
}

fn time(names: Value, value: &str) -> Value {
    let mut row = names;
    row["attribute"] = json!("process_time");
    row["value"] = json!(value);
    row
}

#[test]
fn rows_in_order_stay_as_they_are() {
    let rows = json!([
        time(json!({ "all": true }), "+10%"),
        time(json!({ "classes": ["Press"], "except": { "objects": ["P1"] } }), "1h"),
        time(json!({ "objects": ["B1", "O1"], "classes": ["Big press"] }), "2h"),
        { "objects": ["P1"], "attribute": "availability", "value": "80%" },
        // Another attribute, and one in percent after another, mind no order.
        { "classes": ["Press"], "attribute": "repair_time", "value": "+10%" },
        time(json!({ "objects": ["P2"] }), "-10%"),
        time(json!({ "classes": ["Press"] }), "+50%"),
    ]);
    // `B1` is in `Big press` already, and `P2` and `Big press` have fixed times before a percentage.
    let model = load(rows.clone());
    let first_six = &model.scenarios[0].changes[..6];
    assert_eq!(model.classes_first(first_six).as_deref(), Some(first_six));
}

#[test]
fn a_fixed_value_of_a_class_takes_its_objects_earlier_ones_away() {
    let rows = json!([time(json!({ "objects": ["P1"] }), "1h"), time(json!({ "classes": ["Big press"] }), "+10%"), time(json!({ "classes": ["Press"] }), "2h")]);
    assert_eq!(in_order(rows), json!([time(json!({ "classes": ["Press"] }), "02:00:00")]));
    // Of a row on several, those stay that the class doesn't reach.
    let rows = json!([time(json!({ "objects": ["P1", "O1"] }), "1h"), time(json!({ "classes": ["Press"] }), "2h")]);
    assert_eq!(in_order(rows), json!([time(json!({ "objects": ["O1"] }), "01:00:00"), time(json!({ "classes": ["Press"] }), "02:00:00")]));
}

#[test]
fn a_relative_value_of_a_class_becomes_part_of_its_objects_fixed_one() {
    let rows = json!([time(json!({ "objects": ["P1"] }), "1000s"), time(json!({ "classes": ["Press"] }), "-10%")]);
    assert_eq!(in_order(rows), json!([time(json!({ "classes": ["Press"] }), "-10%"), time(json!({ "objects": ["P1"] }), "00:15:00")]));
}

#[test]
fn what_a_class_leaves_out_keeps_its_value() {
    let rows = json!([time(json!({ "classes": ["Big press"] }), "1h"), time(json!({ "classes": ["Press"], "except": { "objects": ["B1"] } }), "2h")]);
    assert_eq!(
        in_order(rows),
        json!([
            time(json!({ "classes": ["Press"], "except": { "objects": ["B1"] } }), "02:00:00"),
            time(json!({ "classes": ["Big press"] }), "01:00:00"),
            time(json!({ "classes": ["Big press"], "except": { "objects": ["B1"] } }), "02:00:00"),
        ])
    );
}

#[test]
fn breakdowns_turned_off_and_orders_take_away_what_they_overrule() {
    let availability = json!({ "objects": ["P1"], "attribute": "availability", "value": "80%" });
    let off = json!({ "all": true, "attribute": "breakdowns", "value": "off" });
    assert_eq!(in_order(json!([availability, off])), json!([off]));
    let limit = json!({ "objects": ["In"], "attribute": "limit", "value": 3 });
    let orders = json!({ "classes": ["Source"], "attribute": "orders", "value": "December" });
    assert_eq!(in_order(json!([limit, orders])), json!([orders]));
    let makes = json!({ "classes": ["Source"], "attribute": "mu_class", "value": "Frame" });
    assert_eq!(in_order(json!([{ "objects": ["In"], "attribute": "orders", "value": "December" }, makes])), json!([makes]));
    assert_eq!(in_order(json!([{ "objects": ["In"], "attribute": "mu_class", "value": "Frame" }, orders])), json!([orders]));
    // Not a limit, which counts again once an MU class takes the orders' place.
    let back = json!({ "objects": ["In"], "attribute": "mu_class", "value": "Frame" });
    assert_eq!(in_order(json!([limit, orders, back])), json!([limit, orders, back]));
}

#[test]
fn an_attribute_of_ones_own_is_put_in_order_as_any_other() {
    let wear = |names: Value, value: Value| {
        let mut row = names;
        row["attribute"] = json!("wear");
        row["value"] = value;
        row
    };
    let rows = json!([wear(json!({ "objects": ["P1"] }), json!(500)), wear(json!({ "classes": ["Press"] }), json!("-10%"))]);
    assert_eq!(in_order(rows), json!([wear(json!({ "classes": ["Press"] }), json!("-10%")), wear(json!({ "objects": ["P1"] }), json!(450))]));
}

#[test]
fn rows_with_a_problem_and_those_no_order_fits_are_said() {
    let model = load(json!([time(json!({ "objects": ["Nobody"] }), "1h")]));
    assert_eq!(model.classes_first(&model.scenarios[0].changes), None);
    // P1 reads its time from code, which takes no percent: its fixed time has to come first.
    let mut file = file(json!([time(json!({ "objects": ["P1"] }), "1h"), time(json!({ "classes": ["Press"] }), "-10%")]));
    file["instances"][2]["attributes"] = json!({ "process_time": { "code": { "function": "own.time" }, "default": "1s" } });
    let model = crabsim_model::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"));
    assert!(values(&model, &model.scenarios[0].changes).is_some());
    assert_eq!(model.classes_first(&model.scenarios[0].changes), None);
}

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % sides as u64) as usize
    }

    fn some_of(&mut self, names: &[&str], one_in: usize) -> Vec<String> {
        names.iter().filter(|_| self.below(one_in) == 0).map(|name| name.to_string()).collect()
    }

    fn row(&mut self) -> ChangedValue {
        let percent = [-10.0, 50.0, 20.0][self.below(3)];
        let whole = SimTime::from_secs([100_000, 400_000][self.below(2)]);
        let (attribute, value) = match self.below(13) {
            0 => ("breakdowns", NewValue::Off),
            1 | 2 => ("availability", NewValue::Share([80.0, 50.0][self.below(2)])),
            3 => ("repair_time", NewValue::Relative(percent)),
            4 => ("repair_time", NewValue::Time(whole)),
            5 => ("process_time", NewValue::Relative(percent)),
            6 => ("process_time", NewValue::Time(whole)),
            7 => ("limit", NewValue::Count(1 + self.below(5) as u64)),
            8 | 9 => ("mu_class", NewValue::Class(["Frame", "MU"][self.below(2)].into())),
            10 => ("wear", NewValue::Relative(percent)),
            11 => ("wear", NewValue::Own(OwnValue::Number([500.0, 7000.0][self.below(2)]))),
            _ => ("orders", NewValue::Object(["November", "December"][self.below(2)].into())),
        };
        // Names that have it, or most rows would be a problem.
        let of_sources = matches!(attribute, "limit" | "orders" | "mu_class");
        let (objects, classes): (&[&str], &[&str]) = if of_sources { (&["In", "Ordered"], &["Source"]) } else { (if attribute == "wear" { &["P1", "P2", "B1", "B2"] } else { &["P1", "P2", "B1", "B2", "O1"] }, &["Station", "Press", "Big press"]) };
        let attribute = Changeable::named(attribute).unwrap();
        let profile = (attribute.about_breakdowns() && self.below(2) == 0).then(|| ["Jam", "Tool"][self.below(2)].to_string());
        let all = self.below(8) == 0;
        let except = if self.below(3) == 0 { Except { objects: self.some_of(objects, 4), classes: self.some_of(&classes[1.min(classes.len())..], 4) } } else { Except::default() };
        let named = if all { (Vec::new(), Vec::new()) } else { (self.some_of(objects, 4), self.some_of(classes, 3)) };
        ChangedValue { all, objects: named.0, classes: named.1, except, attribute, profile, value }
    }
}

/// Whether a later row on a class changes again what an earlier one gave an object or class in it.
fn out_of_order(model: &Model, rows: &[ChangedValue]) -> bool {
    let of_class = |object: &str, class: &str| model.instances_of(class).iter().any(|&index| model.instances[index as usize].name == object);
    let within = |inner: &str, outer: &str| inner != outer && inner == "Big press" && outer != "Source" || inner == "Press" && outer == "Station";
    rows.iter().enumerate().any(|(place, after)| {
        rows[..place].iter().any(|before| {
            let relative = |row: &ChangedValue| matches!(row.value, NewValue::Relative(_));
            if after.attribute != before.attribute || after.profile != before.profile || relative(after) && relative(before) {
                return false;
            }
            let out = |object: &String| after.except.objects.contains(object) || after.except.classes.iter().any(|class| of_class(object, class));
            // A name in another of the same row, or left out by it, adds nothing to it.
            let gone = |name: &String| before.except.objects.contains(name) || before.except.classes.iter().any(|class| class == name || of_class(name, class) || within(name, class));
            let adds = |name: &String| !gone(name) && !before.classes.iter().any(|class| of_class(name, class) || within(name, class));
            let objects = before.objects.iter().any(|object| adds(object) && !out(object) && (after.all || after.classes.iter().any(|class| of_class(object, class))));
            let left_out = |class: &String| after.except.classes.iter().any(|out| out == class || within(class, out));
            objects || before.classes.iter().any(|class| adds(class) && !left_out(class) && (after.all || after.classes.iter().any(|wider| within(class, wider))))
        })
    })
}

#[test]
fn any_rows_have_the_same_effect_once_in_order() {
    let model = load(json!([]));
    let mut dice = Dice(7);
    let (mut sound, mut changed) = (0, 0);
    // 60,000 were fine when this was written, and again with MU classes and an own attribute.
    for _ in 0..2000 {
        let count = 2 + dice.below(4);
        let rows: Vec<ChangedValue> = (0..count).map(|_| dice.row()).collect();
        let Some(before) = values(&model, &rows) else { continue };
        sound += 1;
        let now = model.classes_first(&rows).unwrap_or_else(|| panic!("no order for {:#}", written(&model, rows.clone())));
        let told = || format!("{:#}\nbecame {:#}", written(&model, rows.clone()), written(&model, now.clone()));
        assert!(values(&model, &now).as_ref() == Some(&before), "{}", told());
        assert!(!out_of_order(&model, &now), "{}", told());
        changed += usize::from(now != rows);
    }
    assert!(sound > 300 && changed > 60, "{sound} could run, {changed} were written again");
}

#[test]
fn a_buffer_without_a_limit_keeps_the_word() {
    let mut file = file(json!([{ "objects": ["Rack"], "attribute": "capacity", "value": 4 }, { "classes": ["Buffer"], "attribute": "capacity", "value": "unlimited" }]));
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Rack", "class": "Buffer", "attributes": { "capacity": 2 } }));
    let model = crabsim_model::load(&file.to_string()).unwrap();
    let now = model.classes_first(&model.scenarios[0].changes).unwrap();
    assert_eq!(now, model.scenarios[0].changes[1..]);
    assert_eq!(values(&model, &now).unwrap()[10].capacity, Some(Capacity::Unlimited));
}
