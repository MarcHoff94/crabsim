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
fn a_carriers_places_reach_the_description_for_a_view_to_arrange_its_load() {
    let mut file = carrier_loop();
    file["classes"][0]["attributes"]["capacity"] = json!({ "x": 3, "y": 2, "z": 2 });
    let model = load(&file.to_string()).unwrap();
    let description = model.to_description();
    let pallet = description.mu_kind(index(&model, "Pallets") as u32);
    assert_eq!(description.capacity(pallet), 12);
    assert_eq!(description.carrier_places(pallet), Some([3, 2, 2]));
    let part = description.mu_kind(index(&model, "Parts") as u32);
    assert_eq!(description.carrier_places(part), None, "a part carries nothing");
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


/// The loop with these expectations, run deterministically for an hour as a check runs it,
/// counting its MU classes, and each line's verdict.
fn judged(lines: Value) -> Vec<crabsim_model::expect::Judgement> {
    use crabsim_model::expect;
    let mut file = carrier_loop();
    file["expectations"] = lines;
    let model = load(&file.to_string()).unwrap();
    let bound = model.bound_expectations();
    let watches = model.entry_watches(&bound);
    // A loop of carriers counts every MU class, the built-in MU first.
    assert_eq!(watches.mu_classes, ["MU", "Pallet", "Part"]);
    let mut run = model.to_description().build_deterministic(0);
    run.watch(watches.list.clone());
    run.count_mu_classes(watches.mu_class_kinds.clone());
    run.init().unwrap();
    let length = SimTime::from_secs(3600);
    run.advance_to(length).unwrap();
    let observed = expect::observe(&bound, &run.state(), &std::collections::BTreeMap::new(), SimTime::ZERO, length, &watches);
    assert!(expect::broken_limits(&bound, &observed).is_empty());
    bound.iter().zip(&observed).map(|(bound, observed)| expect::judge(bound, std::slice::from_ref(observed), true, length)).collect()
}

#[test]
fn expectations_on_an_mu_class_read_its_mus_in_the_run_and_its_empty_carriers() {
    use crabsim_model::expect::Verdict;
    let lines = json!([
        { "id": "pallets", "text": "Pallet.mus now >= 3" },
        { "id": "never-more", "text": "Pallet.mus always <= 3" },
        { "id": "on-average", "text": "Pallet.mean_mus since start > 2.9" },
        // Three pallets take turns, one every 30 s: each carries parts from its first part's load
        // to its unload, about 35 s of its 90 s round, and waits empty the rest.
        { "id": "empty", "text": "Pallet.empty_share since start > 55%" },
        { "id": "not-that-empty", "text": "Pallet.empty_share since start < 65%" },
        { "id": "every-mu", "text": "MU.max_mus since start >= 5" },
        { "id": "too-few", "text": "Pallet.mus always <= 2" }
    ]);
    let judged = judged(lines);
    let verdicts: Vec<Verdict> = judged.iter().map(|judgement| judgement.verdict).collect();
    assert_eq!(verdicts, [Verdict::Met, Verdict::Met, Verdict::Met, Verdict::Met, Verdict::Met, Verdict::Met, Verdict::NotMet], "{judged:#?}");
}

#[test]
fn a_model_without_carriers_counts_only_for_a_line_about_an_mu_class() {
    let file = json!({
        "format_version": 3,
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    let model = load(&file.to_string()).unwrap();
    assert!(model.entry_watches(&model.bound_expectations()).mu_classes.is_empty());
    let mut with_line = file.clone();
    with_line["expectations"] = json!([{ "id": "wip", "text": "MU.mus always <= 1" }]);
    let model = load(&with_line.to_string()).unwrap();
    assert_eq!(model.entry_watches(&model.bound_expectations()).mu_classes, ["MU"]);
}

#[test]
fn a_line_about_an_mu_class_that_doesnt_fit_is_a_problem() {
    let with = |text: &str| {
        let mut file = carrier_loop();
        file["expectations"] = json!([{ "id": "e1", "text": text }]);
        file
    };
    assert_found(&with("every Pallet.mus now <= 3"), "/expectations/0/text", "takes no `every` or `mean`");
    assert_found(&with("Pallet.working_share since start < 50%"), "/expectations/0/text", "an MU class has no `working_share`: its figures are mean_mus, max_mus, mus, empty_share");
    assert_found(&with("Pallet.mean_mus last 1h <= 3"), "/expectations/0/text", "is read since start, not last 1h");
    assert_found(&with("Pallet.mus always >= 1"), "/expectations/0/text", "is an upper one");
    assert_found(&with("Return.empty_share since start < 50%"), "/expectations/0/text", "has no `empty_share`");
    assert_found(&with("Part.empty_share since start < 50%"), "/expectations/0/text", "`Part` carries nothing: neither it nor a class derived from it has a `capacity`");
    // Every MU class counts its derived classes' carriers: the built-in MU has the Pallets'.
    let mut every_mu = carrier_loop();
    every_mu["expectations"] = json!([{ "id": "e1", "text": "MU.empty_share since start < 90%" }]);
    assert!(load(&every_mu.to_string()).is_ok());
}

#[test]
fn a_line_about_each_entering_mus_attribute_or_load_is_judged_by_the_mus_that_break_it() {
    use crabsim_model::expect::Verdict;
    let lines = json!([
        { "id": "full", "text": "Disassembly.entering_mu.load.Part = 2" },
        { "id": "no-pallets-on-pallets", "text": "Disassembly.entering_mu.load.Pallet = 0" },
        { "id": "back-empty", "text": "Return.entering_mu.load = 0" },
        { "id": "too-full", "text": "Disassembly.entering_mu.load >= 3" },
        // Parts are blue from their Source; Pallets have no colour, and aren't judged.
        { "id": "blue", "text": "Assembly.entering_mu.colour = blue" },
        // Pallets carry `order` 1 to 3, Parts its default, 0.
        { "id": "orders", "text": "Assembly.entering_mu.order <= 3" },
        { "id": "ordered", "text": "Assembly.entering_mu.order >= 1" }
    ]);
    let judged = judged(lines);
    let verdicts: Vec<Verdict> = judged.iter().map(|judgement| judgement.verdict).collect();
    assert_eq!(verdicts, [Verdict::Met, Verdict::Met, Verdict::Met, Verdict::NotMet, Verdict::Met, Verdict::Met, Verdict::NotMet], "{judged:#?}");
    // The first MU that broke one is named, with its class.
    let broken = judged[6].violation.as_ref().unwrap();
    assert_eq!(broken.1.class.as_deref(), Some("Part"));
}

#[test]
fn a_line_about_each_entering_mus_attribute_or_load_is_saved_canonical_and_checked() {
    let mut file = carrier_loop();
    file["expectations"] = json!([
        { "id": "e1", "text": "every Station.entering_mu.load.Part   >=   2" },
        { "id": "e2", "text": "Assembly.entering_mu.baked <= 2min" }
    ]);
    let saved = load(&file.to_string()).unwrap().save();
    assert!(saved.contains("every Station.entering_mu.load.Part >= 2"), "{saved}");
    assert!(saved.contains("Assembly.entering_mu.baked <= 2min"), "{saved}");
    let with = |text: &str| {
        let mut file = carrier_loop();
        file["expectations"] = json!([{ "id": "e1", "text": text }]);
        file
    };
    let at = "/expectations/0/text";
    assert_found(&with("Assembly.entering_mu.weight > 1"), at, "no MU class has an attribute `weight`");
    assert_found(&with("Assembly.entering_mu.clas = Part"), at, "did you mean `class`?");
    assert_found(&with("Assembly.entering_mu.colour = green"), at, "no MU ever has `colour` `green`");
    assert_found(&with("Assembly.entering_mu.checked > true"), at, "`entering_mu.checked` is a bool, compared with = or !=");
    assert!(problems(&with("Assembly.entering_mu.mus always <= 3")).iter().any(|problem| problem.contains("not `mus`")));
    assert!(problems(&with("Disassembly.entering_mu.load.Part always = 0")).iter().any(|problem| problem.contains("no scope word, not `always`")));
    // An attribute can't take a figure's name, which `entering_mu.` would read as the figure.
    let mut state = carrier_loop();
    state["classes"][1]["attributes"]["mu_attributes"]["state"] = json!({ "type": "text", "default": "raw" });
    assert_found(&state, "/classes/1/attributes/mu_attributes/state", "an attribute can't be called `state`, a figure's name");
    assert_found(&with("Assembly.entering_mu.order = many"), at, "`many` is not a value of `entering_mu.order`");
    assert_found(&with("Assembly.entering_mu.load.Lid = 0"), at, "`Lid` isn't an MU class");
    assert_found(&with("Assembly.entering_mu.load >= 1.5"), at, "a load is a whole number of MUs");
    assert_found(&with("model.entering_mu.load = 0"), at, "the model has no `load`");
    assert_found(&with("Assembly.entering_mu.order in 1, 2"), at, "is compared with >=, <=, >, <, = or !=");
}

#[test]
fn a_load_of_a_class_whose_name_has_spaces_reads_and_survives_a_rename() {
    let mut file = carrier_loop();
    file["expectations"] = json!([{ "id": "full", "text": "Disassembly.entering_mu.load.Part = 2" }]);
    let text = file.to_string().replace("\"Part\"", "\"Big part\"").replace("load.Part", "load.Big part");
    let model = load(&text).unwrap();
    assert_eq!(model.expectations[0].text, "Disassembly.entering_mu.load.Big part = 2");
    assert!(load(&model.save()).is_ok());
}
