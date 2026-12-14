//! Carriers, joining and MU attributes in a model file (ADR 0036, spec issue 235, PR 3): read,
//! saved canonical, checked and run.

use crabsim::SimTime;
use crabsim_model::{load, AttributeType, Choose, MuValue, PartsCount, SourceMuValue, UnloadChoose};
use serde_json::{json, Value};

/// A loop of 3 pallets: the Assembly station loads 2 parts onto each, the Disassembly station
/// sends the parts to Shipping by its first exit and the pallet back round by its second, through
/// a Buffer, so the two stations never wait for each other.
fn carrier_loop() -> Value {
    json!({
        "format_version": 3,
        "classes": [
            { "name": "Pallet", "parent": "MU", "attributes": { "capacity": { "x": 2, "y": 1, "z": 1 }, "mu_attributes": { "order": { "type": "int" } } } },
            { "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "order": { "type": "int" }, "colour": { "type": "text", "default": "red" }, "checked": { "type": "bool" }, "baked": { "type": "time", "default": "1:30" } } } }
        ],
        "instances": [
            { "name": "Pallets", "class": "Source", "attributes": { "mu_class": "Pallet", "limit": 3, "mu_values": { "order": { "from": "sequence" } } } },
            { "name": "Parts", "class": "Source", "attributes": { "interval": "10", "mu_class": "Part", "mu_values": { "colour": "blue" } } },
            { "name": "Assembly", "class": "AssemblyStation", "attributes": { "process_time": "20", "main": { "class": "Pallet" }, "parts": [{ "entrance": 2, "count": 2 }] } },
            { "name": "Disassembly", "class": "DisassemblyStation", "attributes": { "process_time": "5", "unload": [{ "class": "Part", "exit": 1 }] } },
            { "name": "Shipping", "class": "Drain" },
            { "name": "Return", "class": "Buffer" }
        ],
        "connections": [
            { "from": "Pallets", "to": "Assembly", "exit": 1, "entrance": 1 },
            { "from": "Parts", "to": "Assembly", "exit": 1, "entrance": 2 },
            { "from": "Assembly", "to": "Disassembly", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Return", "exit": 2, "entrance": 1 },
            { "from": "Return", "to": "Assembly", "exit": 1, "entrance": 3 }
        ]
    })
}

fn problems(file: &Value) -> Vec<String> {
    load(&file.to_string()).expect_err("the file has problems").iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn assert_found(file: &Value, pointer: &str, part: &str) {
    let found = problems(file);
    assert!(found.iter().any(|problem| problem.starts_with(&format!("{pointer}: ")) && problem.contains(part)), "no problem at {pointer} saying {part:?} in {found:#?}");
}

fn index(model: &crabsim_model::Model, name: &str) -> usize {
    model.instances.iter().position(|instance| instance.name == name).unwrap()
}

#[test]
fn a_carrier_loop_is_read_saved_canonical_and_read_back_the_same() {
    let model = load(&carrier_loop().to_string()).unwrap();
    let pallet = model.resolve_class("Pallet").unwrap();
    assert_eq!(pallet.attributes.carrier.map(|carrier| carrier.places()), Some(2));
    let part = model.mu_attributes_of("Part");
    assert_eq!(part.iter().map(|attribute| (attribute.name.as_str(), attribute.kind)).collect::<Vec<_>>(), [
        ("order", AttributeType::Int),
        ("colour", AttributeType::Text),
        ("checked", AttributeType::Bool),
        ("baked", AttributeType::Time)
    ]);
    assert_eq!(part[3].default, Some(MuValue::Time(SimTime::from_secs(90))));
    let assembly = &model.instances[index(&model, "Assembly")].attributes;
    assert_eq!(assembly.main, Some(Choose::Class("Pallet".into())));
    assert_eq!(assembly.parts.as_ref().unwrap()[0].count, PartsCount::Fixed(2));
    let unload = model.instances[index(&model, "Disassembly")].attributes.unload.clone().unwrap();
    assert_eq!(unload[0].choose, UnloadChoose::Class("Part".into()));
    assert_eq!(unload[0].count, crabsim::UnloadCount::All);
    let pallets = &model.instances[index(&model, "Pallets")].attributes;
    assert_eq!(pallets.limit, Some(3));
    assert_eq!(pallets.mu_values.as_ref().unwrap().attributes, [("order".to_string(), SourceMuValue::Sequence)]);
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved);
    // Attributes get ids in alphabetical order, texts sorted after no text.
    let table = model.mu_attribute_table();
    assert_eq!(table.names, ["baked", "checked", "colour", "order"]);
    assert_eq!(table.texts, ["", "blue", "red"]);
}

#[test]
fn a_carrier_loop_runs_parts_to_shipping_and_keeps_its_pallets() {
    let model = load(&carrier_loop().to_string()).unwrap();
    let mut run = model.to_description().build(0);
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(3600)).unwrap();
    let state = run.state();
    let shipped = state.objects[index(&model, "Shipping")].statistics.mus_in;
    // The Assembly station loads 2 parts coming 10 s apart, then works 20 s: a pallet about every
    // 30 s, 240 parts an hour, less those still on their way.
    assert!((220..=240).contains(&shipped), "{shipped} parts shipped");
    assert_eq!(state.objects[index(&model, "Pallets")].statistics.mus_out, 3);
}

#[test]
fn mu_values_and_rule_lines_on_attributes_and_loads_run() {
    let mut file = carrier_loop();
    // Blue parts go to Shipping, the rest to Rework; a pallet with a load goes on.
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Rework", "class": "Drain" }));
    file["instances"][3]["attributes"]["unload"] = json!([{ "class": "Part", "exit": 1 }]);
    file["instances"][3]["attributes"]["distribution"] =
        json!({ "rules": ["when mu.colour = blue then to Shipping", "when mu.load.Part >= 1 then to Shipping", "when mu.order > 0 then to Return", "otherwise to Rework"] });
    file["connections"].as_array_mut().unwrap().push(json!({ "from": "Disassembly", "to": "Rework", "exit": 3, "entrance": 1 }));
    let model = load(&file.to_string()).unwrap();
    let crabsim_model::DistributionStrategy::Rules(rules) = model.instances[index(&model, "Disassembly")].attributes.distribution.clone().unwrap() else { panic!("rules") };
    assert_eq!(rules.lines[1], "when mu.load.Part >= 1 then to Shipping");
    let mut run = model.to_description().build(0);
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(3600)).unwrap();
    let state = run.state();
    assert!(state.objects[index(&model, "Shipping")].statistics.mus_in > 100);
    assert_eq!(state.objects[index(&model, "Rework")].statistics.mus_in, 0);
}

#[test]
fn carriers_joining_and_attributes_that_dont_fit_are_problems() {
    let mut file = carrier_loop();
    file["classes"][0]["attributes"]["mu_attributes"]["load"] = json!({ "type": "int" });
    file["classes"][1]["attributes"]["mu_attributes"]["order"] = json!({ "type": "text" });
    assert_found(&file, "/classes/0/attributes/mu_attributes/load", "can't be called `load`");
    assert_found(&file, "/classes/1/attributes/mu_attributes/order", "one type in the whole model");

    // `entering_mu.` reads these, so an attribute can't have their names.
    let mut file = carrier_loop();
    file["classes"][1]["attributes"]["mu_attributes"]["step"] = json!({ "type": "int" });
    assert_found(&file, "/classes/1/attributes/mu_attributes/step", "`entering_mu.step`");

    // A misspelt key of a Source's own values is pointed at like an attribute.
    let mut file = carrier_loop();
    file["instances"][0]["attributes"]["mu_values"]["lenght"] = json!(2);
    assert_found(&file, "/instances/0/attributes/mu_values/lenght", "did you mean `length`?");

    let mut file = carrier_loop();
    file["instances"][0]["attributes"]["mu_values"] = json!({ "colour": "green", "order": 2.5 });
    assert_found(&file, "/instances/0/attributes/mu_values/colour", "MU class `Pallet` has no attribute `colour`");
    assert_found(&file, "/instances/0/attributes/mu_values/order", "is not a value of `order`");

    let mut file = carrier_loop();
    file["instances"][1]["attributes"]["mu_values"] = json!({ "colour": { "from": "sequence" } });
    assert_found(&file, "/instances/1/attributes/mu_values/colour", "only an int attribute");

    let mut file = carrier_loop();
    file["instances"][2]["attributes"]["parts"] = json!([{ "entrance": 4, "count": 3 }, { "class": "Wheel" }, { "class": "Part", "count": "mu.colour", "match": "size" }]);
    assert_found(&file, "/instances/2/attributes/parts/0", "there is no entrance 4: it has 3");
    assert_found(&file, "/instances/2/attributes/parts/1", "`Wheel` is not an MU class");
    assert_found(&file, "/instances/2/attributes/parts/2/count", "a count reads an int attribute");
    assert_found(&file, "/instances/2/attributes/parts/2/match", "no MU class has an attribute `size`");
    assert_found(&file, "/instances/2/attributes/parts", "its parts are 4 MUs, and the main MU's class `Pallet` carries 2");

    let mut file = carrier_loop();
    file["classes"][0]["attributes"].as_object_mut().unwrap().remove("capacity");
    file["instances"][2]["attributes"].as_object_mut().unwrap().remove("parts");
    assert_found(&file, "/instances/2/attributes/main", "carries nothing");
    assert_found(&file, "/instances/2", "needs its `parts`");

    let mut file = carrier_loop();
    file["instances"][3]["attributes"]["unload"] = json!([{ "class": "Part", "exit": 1 }, { "where": { "attribute": "checked", "equals": "yes" }, "exit": 2 }, { "class": "Part", "exit": 5 }]);
    assert_found(&file, "/instances/3/attributes/unload/1", "is not a value of `checked`, which is a bool");
    assert_found(&file, "/instances/3/attributes/unload/2/exit", "there is no exit 5: it has 2");
    assert_found(&file, "/instances/3/attributes/unload", "each of its 2 exits has one");

    // A text no default or Source gives can't be on any MU.
    let mut file = carrier_loop();
    file["instances"][3]["attributes"]["unload"] = json!([{ "where": { "attribute": "colour", "equals": "blu" }, "exit": 1 }]);
    assert_found(&file, "/instances/3/attributes/unload/0", "no MU ever has `colour` `blu`");
    assert_found(&file, "/instances/3/attributes/unload/0", "did you mean `blue`?");

    let mut file = carrier_loop();
    file["instances"][4]["attributes"] = json!({ "capacity": { "x": 2 } });
    file["instances"][2]["attributes"]["start"] = json!("batch");
    file["instances"][0]["attributes"]["limit"] = json!(0);
    assert_found(&file, "/instances/4/attributes/capacity", "a Drain has no attribute `capacity`");
    assert_found(&file, "/instances/2/attributes/start", "\"all_parts\" or \"each_part\"");
    assert_found(&file, "/instances/0/attributes/limit", "at least 1");
}

#[test]
fn rule_lines_on_attributes_are_checked_by_type() {
    let mut file = carrier_loop();
    file["instances"].as_array_mut().unwrap().push(json!({ "name": "Rework", "class": "Drain" }));
    file["connections"].as_array_mut().unwrap().push(json!({ "from": "Disassembly", "to": "Rework", "exit": 3, "entrance": 1 }));
    file["instances"][3]["attributes"]["distribution"] = json!({ "rules": [
        "when mu.colour > red then to Shipping",
        "when mu.weight = 3 then to Shipping",
        "when mu.baked >= lots then to Shipping",
        "when mu.load.Wheel = 1 then to Shipping",
        "when mu.class = Part then to Shipping",
        "when mu.colour = Blue then to Shipping",
        "otherwise to Rework"
    ] });
    let found = problems(&file);
    let at = |line: usize, part: &str| {
        let pointer = format!("/instances/3/attributes/distribution/rules/{line}: ");
        assert!(found.iter().any(|problem| problem.starts_with(&pointer) && problem.contains(part)), "no problem at line {line} saying {part:?} in {found:#?}");
    };
    at(0, "`mu.colour` is a text, compared with = or !=");
    at(1, "no MU class has an attribute `weight`");
    at(2, "`lots` is not a value of `mu.baked`, which is a time");
    at(3, "`Wheel` isn't an MU class");
    at(4, "`class` is read without `mu.`");
    at(5, "no MU ever has `colour` `Blue`");
}

