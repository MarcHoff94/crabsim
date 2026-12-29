//! What the window shows of the type system (ADR 0044): each attribute's name and type, a field
//! for each type, when/then lines as rows picked from lists, and the attributes that are a list
//! of entries. No window, as in the other UI tests.

use crabsim_model::{Attribute, Type};
use crabsim_window::attributes::{mu_values_summary, Form, Names};
use crabsim_window::entry_rows::OwnField;
use crabsim_window::pick::{Entries, Entry};
use crabsim_window::rule_rows::{Gives, RuleRow, RuleRows};
use crabsim_window::value_types::{read, shown, type_label, Drawn, Part};
use serde_json::{json, Value};
use std::sync::Arc;

fn named(names: &[&str]) -> Entries {
    Arc::new(names.iter().map(|&name| Entry::from(name)).collect())
}

fn own(name: &str, kind: Type, words: &[&str], default: &str) -> OwnField {
    OwnField { name: name.into(), kind, offers: named(words), default: default.into(), declared_by: "Frame".into() }
}

/// A model with two MU classes, an enum and two MU attributes.
fn names(built_in: &str) -> Names {
    let declared = vec![own("doors", Type::Int, &[], "2"), own("colour", Type::Enum("Colour".into()), &["red", "blue"], "red")];
    Names {
        built_in: built_in.into(),
        mu_classes: named(&["MU", "Frame", "Door"]),
        destinations: named(&["Mill", "Paint"]),
        mu_attributes: declared.clone(),
        known_attributes: Arc::new(declared),
        enums: Arc::new(vec![("Colour".into(), named(&["red", "blue"]))]),
        object_classes: Arc::new(vec![("Press".into(), named(&["Mill"]))]),
        instances: named(&["Mill", "Paint"]),
        ..Names::default()
    }
}

// ---------- Names and types ----------

#[test]
fn an_attributes_type_stands_beside_its_name() {
    let name = |attribute: &str, built_in: &str| type_label(attribute, built_in).name;
    assert_eq!(name("process_time", "Station"), "Time");
    assert_eq!(name("speed", "Conveyor"), "Speed");
    assert_eq!(name("booking_point", "MU"), "Share");
    assert_eq!(name("turns", "CrossConveyor"), "List<Side>");
    assert_eq!(name("mu_class", "Source"), "Class<MU>");
    assert_eq!(name("dimensions", "Station"), "", "a group's fields have a type each");
    let time = type_label("process_time", "Station").about;
    assert!(time.contains("when/then lines"), "{time}");
    let exit = type_label("exit_strategy", "Buffer").about;
    assert!(exit.contains("first_in_first_out") && exit.contains("last_in_first_out"), "{exit}");
}

/// Every hover text is short, as any other in the window.
#[test]
fn what_is_said_of_every_type_is_short() {
    for attribute in Attribute::ALL {
        for built_in in ["Station", "Source", "AssemblyStation", "DisassemblyStation", "Conveyor", "Buffer", "MU"] {
            let label = type_label(attribute.name(), built_in);
            assert!(label.about.chars().count() <= 160, "{} of a {built_in}: {}", attribute.name(), label.about);
            assert!(label.name.chars().count() <= 24, "{} of a {built_in}: {}", attribute.name(), label.name);
        }
    }
}

// ---------- One field for each type ----------

#[test]
fn a_field_fits_its_type() {
    let drawn = |kind: Type| Part::new("", kind, None).drawn();
    assert_eq!(drawn(Type::Bool), Drawn::Tick);
    assert_eq!(drawn(Type::Enum("ExitStrategy".into())), Drawn::Menu);
    assert_eq!(drawn(Type::Object(None)), Drawn::List);
    assert_eq!(drawn(Type::Class(None)), Drawn::List);
    assert_eq!(drawn(Type::Time), Drawn::Text);
    assert_eq!(Part::new("", Type::Bool, None).or_empty("false").drawn(), Drawn::Menu, "left empty, a tick would say false");
}

#[test]
fn numbers_are_read_in_their_unit_and_shares_in_percent() {
    assert_eq!(read(&Type::Length, "600 mm"), Ok(json!(0.6)));
    assert_eq!(read(&Type::Length, "0.6"), Ok(json!(0.6)));
    assert_eq!(read(&Type::Speed, "30 m/min"), Ok(json!(0.5)));
    assert_eq!(read(&Type::Share, "97"), Ok(json!("97%")));
    assert_eq!(read(&Type::Share, "97 %"), Ok(json!("97%")));
    assert_eq!(shown(&Type::Share, &json!("97%")), "97");
    assert_eq!(shown(&Type::Share, &json!(0.5)), "50", "as older files write it");
    assert_eq!(shown(&Type::Share, &json!("99.9%")), "99.9");
    for (kind, typed) in [(Type::Int, "2.5"), (Type::Float, "x"), (Type::Time, "soon"), (Type::Length, "3 kg"), (Type::Share, "many")] {
        assert!(read(&kind, typed).unwrap_err().contains(typed), "{kind}");
    }
}

/// An Assembly station's `start` has other words than a Station's, which the window once offered.
#[test]
fn an_enum_offers_the_words_of_its_own_object() {
    let offered = |built_in: &str| Form::for_attribute("start", None, &[], &names(built_in)).parts[0].offers.iter().map(|entry| entry.name.clone()).collect::<Vec<_>>();
    assert_eq!(offered("Station"), ["individual", "batch"]);
    assert_eq!(offered("AssemblyStation"), ["all_parts", "each_part"]);
}

// ---------- When/then lines ----------

#[test]
fn a_line_of_an_mu_class_is_picked_and_every_other_stays_text() {
    let lines = [
        "when class = Frame then to Mill",
        "when class = Door then default",
        "when class = Frame or class = Door then to Mill",
        "when mu.doors > 2 then to Paint",
        "otherwise smallest working_share",
    ];
    let rows = RuleRows::from_lines(Gives::Object, lines);
    let class = |class: &str, then: &str| RuleRow::Class { class: class.into(), then: then.into() };
    assert_eq!(rows.rows[..2], [class("Frame", "Mill"), class("Door", "default")]);
    assert!(rows.rows[2..].iter().all(|row| matches!(row, RuleRow::Text(_))), "{:?}", rows.rows);
    assert_eq!(rows.lines().unwrap(), lines, "written back letter for letter");
    let times = RuleRows::from_lines(Gives::Time, ["when class = Frame then 30s", "otherwise default"]);
    assert_eq!(times.rows[0], class("Frame", "30s"));
    assert_eq!(times.lines().unwrap(), ["when class = Frame then 30s", "otherwise default"]);
}

#[test]
fn a_rule_is_added_picked_moved_and_removed() {
    let mut rows = RuleRows::from_lines(Gives::Object, []);
    rows.add_class();
    assert!(rows.unfinished() && rows.lines().unwrap_err().contains("rule 1 needs an MU class"));
    let RuleRow::Class { class, then } = &mut rows.rows[0] else { panic!() };
    *class = "Frame".into();
    then.push_str("Mill");
    assert_eq!(rows.lines().unwrap(), ["when class = Frame then to Mill"]);
    rows.add_text();
    rows.swap_with_next(0);
    assert!(matches!(rows.rows[0], RuleRow::Text(_)));
    rows.remove(0);
    // As text and back, the rows are the same.
    let before = rows.clone();
    rows.as_text();
    assert_eq!(rows.text.as_deref(), Some("when class = Frame then to Mill"));
    rows.text.as_mut().unwrap().push_str("\nwhen class = Door then to Paint\n");
    assert_eq!(rows.lines().unwrap().len(), 2);
    rows.as_rows();
    assert_eq!((rows.rows.len(), &rows.rows[0]), (2, &before.rows[0]));
}

// ---------- Lists of entries ----------

fn whole(attribute: &str, built_in: &str, value: Value) -> Form {
    let form = Form::for_attribute(attribute, Some(&value), &[], &names(built_in));
    assert_eq!(form.value(), Ok(value.clone()), "{attribute} read and written");
    assert!(form.matches(Some(&value)), "{attribute}: nothing waits");
    form
}

#[test]
fn parts_unload_and_mu_attributes_are_rows_that_go_round() {
    whole("parts", "AssemblyStation", json!([{ "entrance": 2, "count": 4 }, { "class": "Door", "count": "mu.doors", "process_time": "0:20", "match": "colour" }]));
    whole("unload", "DisassemblyStation", json!([{ "class": "Door", "count": "up to 3", "exit": 2 }, { "where": { "attribute": "colour", "equals": "red" }, "exit": 1 }, { "where": { "attribute": "doors", "equals": 4 }, "count": 1, "exit": 1 }]));
    let mut form = whole("own_attributes", "MU", json!({ "doors": { "type": "Int", "default": 2 }, "colour": { "type": "Colour", "default": "blue" }, "order": { "type": "String" } }));
    // Another type gives its default a field of that type, and what doesn't read as one goes.
    let rows = form.entries.as_mut().unwrap();
    rows.rows[0][1].text = "Colour".into();
    rows.follow(0);
    assert_eq!((rows.rows[0][2].drawn(), rows.rows[0][2].text.as_str()), (Drawn::Menu, ""));
    rows.rows[2][0].text = "doors".into();
    assert!(form.value().unwrap_err().contains("two attributes are named `doors`"));
}

/// Any of the types an attribute of one's own can have is chosen in its row, an object of one class
/// too, and its default is then a field of that type.
#[test]
fn an_attribute_of_ones_own_can_be_an_object_of_one_class() {
    let mut form = whole("own_attributes", "Station", json!({ "next": { "type": "Object<Press>", "default": "Mill" }, "any": { "type": "Object" } }));
    let rows = form.entries.as_mut().unwrap();
    let offered = |part: &Part| part.offers.iter().map(|entry| entry.value.clone()).collect::<Vec<_>>();
    let types = offered(&rows.rows[0][1]);
    for kind in ["Int", "Float", "Bool", "Time", "Length", "Speed", "Share", "Angle", "String", "Object", "Colour", "Object<Press>"] {
        assert!(types.iter().any(|known| known == kind), "{kind} in {types:?}");
    }
    assert_eq!(offered(&rows.rows[0][2]), ["Mill"], "only the objects of its class");
    assert_eq!(offered(&rows.rows[1][2]), ["Mill", "Paint"]);
    assert_eq!(rows.rows[1][2].empty.as_deref(), Some("no object"));
}

#[test]
fn a_part_goes_by_its_entrance_or_its_class_and_never_both() {
    let mut form = Form::for_attribute("parts", None, &[], &names("AssemblyStation"));
    form.entries.as_mut().unwrap().add();
    assert!(form.unfinished() && form.value().unwrap_err().contains("its entrance or its class"));
    let row = &mut form.entries.as_mut().unwrap().rows[0];
    (row[0].text, row[1].text) = ("2".into(), "Door".into());
    assert!(form.value().is_err() && !form.unfinished());
    form.entries.as_mut().unwrap().rows[0][0].text.clear();
    assert_eq!(form.value(), Ok(json!([{ "class": "Door" }])));
}

/// Applying another value of a Source's own MU values used to drop those its MU class declares.
#[test]
fn a_sources_mu_values_keep_the_attributes_of_its_mu_class() {
    let value = json!({ "length": 1.2, "doors": 4, "order": { "from": "sequence" } });
    let mut form = whole("mu_values", "Source", value);
    let part = |form: &Form, label: &str| form.parts.iter().position(|part| part.label == label).unwrap_or_else(|| panic!("no {label}"));
    let (doors, colour) = (part(&form, "doors"), part(&form, "colour"));
    assert_eq!((form.parts[doors].text.as_str(), form.parts[colour].drawn()), ("4", Drawn::Menu));
    form.parts[colour].text = "blue".into();
    assert_eq!(form.value(), Ok(json!({ "length": 1.2, "doors": 4, "colour": "blue", "order": { "from": "sequence" } })));
    assert_eq!(mu_values_summary(&form.value().unwrap()), "length 1.2 m, doors 4, colour blue, order from sequence");
}

#[test]
fn an_mu_class_capacity_and_a_main_mu_go_round() {
    whole("capacity", "MU", json!({ "x": 2, "y": 3, "z": 1 }));
    whole("main", "AssemblyStation", json!({ "entrance": 1 }));
    whole("main", "AssemblyStation", json!({ "class": "Frame" }));
}
