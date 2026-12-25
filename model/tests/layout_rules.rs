//! Layout rules (ADR 0046, spec issue 416, PR L7): expectations about the model itself, read,
//! checked and judged without a run.

use crabsim_model::expect::{Check, Verdict};
use crabsim_model::{load, load_layout, rename_in_file, Answer, Layout, LayoutFigure, LayoutJudgement, LayoutRule, Model, Renamed};
use serde_json::{json, Value};

/// A model of these instances with these rules agreed, `e1`, `e2` and so on, standing in `hall 3`.
fn file(instances: Value, rules: &[&str]) -> Value {
    let expectations: Vec<Value> = rules.iter().enumerate().map(|(at, text)| json!({ "id": format!("e{}", at + 1), "text": text })).collect();
    json!({
        "format_version": 5,
        "layout": { "name": "hall 3" },
        "classes": [
            { "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } },
            { "name": "Half pallet", "parent": "Pallet", "attributes": { "length": 0.6 } },
            { "name": "Press", "parent": "Station" }
        ],
        "instances": instances,
        "expectations": expectations,
        "scenarios": [{ "name": "Normal" }]
    })
}

fn model(instances: Value, rules: &[&str]) -> Model {
    load(&file(instances, rules).to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn problems(file: &Value) -> Vec<String> {
    load(&file.to_string()).err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn hall() -> Layout {
    load_layout(&json!({ "layout_version": 1, "hall": { "outline": [[0, 0], [20, 0], [20, 10], [0, 10]] } }).to_string()).unwrap()
}

fn station(name: &str, x: f64, y: f64, z: f64) -> Value {
    json!({ "name": name, "class": "Press", "position": { "x": x, "y": y, "z": z }, "attributes": { "dimensions": { "length": 2, "width": 1, "height": 1.5, "rotation_degrees": 0 } } })
}

fn conveyor(name: &str, (x, y, z): (f64, f64, f64), rotation: f64, path: Value) -> Value {
    json!({ "name": name, "class": "Conveyor", "position": { "x": x, "y": y, "z": z },
            "attributes": { "path": path, "max_incline": 60, "dimensions": { "length": 1, "width": 0.6, "height": 0.5, "rotation_degrees": rotation } } })
}

/// The one rule's judgement.
fn judged(instances: Value, rule: &str) -> LayoutJudgement {
    let found = model(instances, &[rule]).judge_layout_rules(Some(&hall()));
    let [one] = <[LayoutJudgement; 1]>::try_from(found).unwrap();
    assert_eq!(one.index, 0);
    one
}

#[test]
fn a_rule_is_read_and_written_in_one_form() {
    for (typed, canonical) in [
        ("model.curves = 0", "model.curves = 0"),
        ("  model.curves=0 ", "model.curves = 0"),
        ("model.floor_space_m2 <= 2000", "model.floor_space_m2 <= 2000"),
        ("model.floor_space_m2 <= 2000.50 m²", "model.floor_space_m2 <= 2000.5"),
        ("model.floor_space_m2 < 2000m2", "model.floor_space_m2 < 2000"),
        ("model.floor_length_m <= 72", "model.floor_length_m <= 72 m"),
        ("model.floor_width_m <= 4800cm", "model.floor_width_m <= 4800 cm"),
        ("model.cross_conveyors <= 3", "model.cross_conveyors <= 3"),
        ("model.overlaps = 0", "model.overlaps = 0"),
        ("model.collisions = 0", "model.collisions = 0"),
        ("model.out_of_place = 0", "model.out_of_place = 0"),
        ("Pallet.length = 1.80 m", "Pallet.length = 1.8 m"),
        ("Pallet.length = 1.8", "Pallet.length = 1.8 m"),
        ("Euro 1.2 x 0.8/Pallet.width != 800 mm", "Euro 1.2 x 0.8/Pallet.width != 800 mm"),
    ] {
        let rule = LayoutRule::parse(typed).unwrap_or_else(|| panic!("{typed} isn't a rule")).unwrap_or_else(|error| panic!("{typed}: {error}"));
        assert_eq!(rule.text(), canonical, "{typed}");
        assert_eq!(LayoutRule::parse(canonical), Some(Ok(rule)));
    }
    let millimetres = LayoutRule::parse("Pallet.length = 1800 mm").unwrap().unwrap();
    assert_eq!((millimetres.value, millimetres.value_text(), millimetres.figure), (1.8, "1800 mm", LayoutFigure::Length));
}

#[test]
fn a_line_about_a_run_is_no_layout_rule() {
    for text in [
        "every Press.working_share since start >= 60%",
        "model.throughput_per_hour last 8h >= 400/h",
        "Weld 1.tool_wear now <= 80%",
        "Assembly.entering_mu.length >= 1",
        "A.length B.mus now <= 5",
        "Pallet.mus now <= 5",
        "Press 1.curves now <= 5",
        "Weld.count = needed for 60/h",
        "",
        "model",
    ] {
        assert_eq!(LayoutRule::parse(text), None, "{text}");
    }
}

#[test]
fn what_is_wrong_with_a_rule_is_said_where_it_is() {
    for (text, at, says) in [
        ("model.curves now = 0", 14, "has no scope word"),
        ("model.curves", 13, "ends before its comparison"),
        ("model.curves =", 15, "ends before its value"),
        ("model.curves = 0.5", 16, "is a whole number, such as `0`"),
        ("model.curves in 0, 1", 14, "is compared with >=, <="),
        ("model.floor_space_m2 <= 2000 ± 5%", 25, "takes no tolerance"),
        ("model.floor_space_m2 <= 20 m", 25, "is in square metres"),
        ("Pallet.length = 1,8 m", 17, "is a length in m, cm, mm or km, such as `1.8 m`, not `1,8 m`"),
        ("Pallet.length = 1.8 kg", 17, "is a length in"),
        ("every Pallet.length = 1.8 m", 1, "takes no `every` or `mean`"),
    ] {
        let error = LayoutRule::parse(text).unwrap_or_else(|| panic!("{text}")).expect_err(text);
        assert!(error.at == at && error.message.contains(says), "{text}: {error}");
        // Whoever reads it as a line about a run is told the same.
        assert_eq!(Check::parse(text), Err(error), "{text}");
    }
    let sound = Check::parse("model.curves = 0").unwrap_err();
    assert!(sound.message.contains("this is a layout rule"), "{sound}");
    // A slip of a figure's name is one, as nothing about a run is that close.
    let slip = Check::parse("model.curve = 0").unwrap_err();
    assert!(slip.at == 7 && slip.message.contains("did you mean `curves`?"), "{slip}");
}

#[test]
fn a_rule_is_checked_against_the_model_and_counts_in_no_scenario() {
    let with = |text: &str, scenarios: Option<Value>| {
        let mut file = file(json!([station("A", 5.0, 5.0, 0.0)]), &[text]);
        if let Some(scenarios) = scenarios {
            file["expectations"][0]["scenarios"] = scenarios;
        }
        problems(&file)
    };
    assert_eq!(with("model.curves = 0", None), Vec::<String>::new());
    assert_eq!(with("model.curves = 0", Some(json!([]))), Vec::<String>::new());
    assert_eq!(with("model.curves = 0", Some(json!(["Normal"]))), ["/expectations/0/scenarios: a layout rule is about the model itself and counts in no scenario: leave `scenarios` out"]);
    assert_eq!(with("Palet.length = 1.2 m", None), ["/expectations/0/text: there is no MU class `Palet`: did you mean `Pallet`?"]);
    assert_eq!(with("Press.length = 1.2 m", None), ["/expectations/0/text: `Press` isn't an MU class: a layout rule on `length` says how large MUs are, such as `Pallet.length = 1.8 m`"]);
    assert_eq!(with("MU.length = 1 m", None), Vec::<String>::new());
    // One that can't be read is a layout rule still, with that one problem.
    let unread = with("model.curves now = 0", None);
    assert!(unread.len() == 1 && unread[0].starts_with("/expectations/0/text: at character 14"), "{unread:?}");
    // Any other line needs a scenario as before.
    assert!(with("A.mus now <= 1", None)[0].contains("at least one scenario"));
}

#[test]
fn a_file_with_rules_saves_as_it_was_read() {
    let model = model(json!([]), &["Pallet.length=1200mm", "model.curves = 0"]);
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["expectations"], json!([{ "id": "e1", "text": "Pallet.length = 1200 mm" }, { "id": "e2", "text": "model.curves = 0" }]));
    assert_eq!(load(&model.save()).unwrap(), model);
    // No run binds, watches or bounds them, and no scenario has them.
    assert!(model.bound_expectations().is_empty() && model.lines_in("Normal").is_empty());
    assert_eq!(model.warnings(), []);
}

#[test]
fn curves_and_cross_conveyors_are_counted_and_named() {
    let bend = json!([{ "straight": 2 }, { "arc": { "radius": 1, "angle": 90 } }, { "arc": { "radius": 1, "angle": -90 } }]);
    let instances = json!([
        conveyor("Feed", (2.0, 2.0, 0.0), 0.0, bend),
        conveyor("Straight", (2.0, 8.0, 0.0), 0.0, json!([{ "straight": 4 }])),
        { "name": "Cross", "class": "CrossConveyor" },
    ]);
    let curves = judged(instances.clone(), "model.curves = 0");
    assert_eq!((curves.verdict, curves.found.as_deref(), curves.why.as_deref(), &curves.objects[..], curves.off_by), (Verdict::NotMet, Some("2"), Some("`Feed` bends 2 times"), &[0][..], 2.0));
    let allowed = judged(instances.clone(), "model.curves <= 2");
    assert_eq!((allowed.verdict, allowed.found.as_deref(), allowed.why, allowed.objects, allowed.off_by), (Verdict::Met, Some("2"), None, vec![], 0.0));
    let cross = judged(instances.clone(), "model.cross_conveyors < 1");
    assert_eq!((cross.verdict, cross.why.as_deref(), &cross.objects[..]), (Verdict::NotMet, Some("the cross conveyors are `Cross`"), &[2][..]));
    // Fewer than asked for: nothing to name.
    let more = judged(json!([]), "model.cross_conveyors >= 2");
    assert_eq!((more.verdict, more.why, more.off_by), (Verdict::NotMet, None, 2.0));
}

#[test]
fn passing_under_another_is_an_overlap_but_no_collision() {
    let crossing = |z: f64| json!([conveyor("Main", (1.0, 5.0, 0.0), 0.0, json!([{ "straight": 10 }])), conveyor("Bridge", (5.0, 1.0, z), 90.0, json!([{ "straight": 8 }]))]);
    let overlaps = judged(crossing(2.5), "model.overlaps = 0");
    assert_eq!(
        (overlaps.verdict, overlaps.why.as_deref(), &overlaps.objects[..]),
        (Verdict::NotMet, Some("`Main` and `Bridge` around (5, 5) m. 1 of them is one object passing under another, which `model.collisions` leaves out"), &[0, 1][..])
    );
    assert_eq!(judged(crossing(2.5), "model.collisions = 0").verdict, Verdict::Met);
    // Main is 0.5 m high: the bridge just above it passes, one lower than that doesn't.
    assert_eq!(judged(crossing(0.5), "model.collisions = 0").verdict, Verdict::Met);
    let low = judged(crossing(0.3), "model.collisions = 0");
    assert_eq!((low.verdict, low.found.as_deref(), low.why.as_deref()), (Verdict::NotMet, Some("1"), Some("`Main` and `Bridge` around (5, 5) m")));
    assert_eq!(judged(crossing(0.0), "model.collisions = 0").verdict, Verdict::NotMet);
    assert_eq!(judged(crossing(-0.5), "model.collisions = 0").verdict, Verdict::Met);
    let warned = model(crossing(0.3), &[]).warnings();
    assert!(warned.iter().any(|warning| warning.message.contains("It is at a height of 0 m there and `Bridge` at 0.3 m, which isn't enough for one to pass under the other, since `Main` is 0.5 m high")), "{warned:?}");
    // One that climbs through the other on its way over it, twice crossing it, runs into it.
    let wave = json!([
        conveyor("Main", (1.0, 5.0, 0.0), 0.0, json!([{ "straight": 14 }])),
        conveyor("Loop", (3.0, 1.0, 2.0), 90.0, json!([{ "straight": 7 }, { "arc": { "radius": 2, "angle": -180 } }, { "straight": { "length": 7, "rise": -4 } }])),
    ]);
    let twice = model(wave, &["model.overlaps = 0", "model.collisions = 0"]).judge_layout_rules(None);
    assert_eq!((twice[0].found.as_deref(), twice[1].found.as_deref()), (Some("1"), Some("1")), "{twice:#?}");
}

#[test]
fn the_floor_taken_is_the_rectangle_around_everything() {
    let instances = json!([station("A", 1.0, 0.5, 0.0), station("B", 11.0, 4.5, 0.0)]);
    let broken = judged(instances.clone(), "model.floor_space_m2 <= 50");
    assert_eq!(
        (broken.verdict, broken.found.as_deref(), broken.why.as_deref(), broken.objects.is_empty()),
        (Verdict::NotMet, Some("60 m²"), Some("the rectangle around all objects is 12 m long and 5 m wide"), true)
    );
    assert!((broken.off_by - 10.0).abs() < 1e-9);
    // Exactly as much as allowed is met, whatever rounding makes of it.
    let turned = json!([station("A", 0.1 + 0.2, 0.5, 0.0), station("B", 10.3, 4.5, 0.0)]);
    assert_eq!(judged(turned, "model.floor_space_m2 <= 60").verdict, Verdict::Met);
    assert_eq!(judged(instances.clone(), "model.floor_length_m <= 12 m").verdict, Verdict::Met);
    assert_eq!(judged(instances, "model.floor_width_m < 500 cm").verdict, Verdict::NotMet);
}

#[test]
fn what_is_out_of_place_needs_a_hall() {
    let instances = json!([station("A", 5.0, 5.0, 0.0), station("B", 20.0, 5.0, 0.0), station("C", 50.0, 5.0, 0.0)]);
    let found = judged(instances.clone(), "model.out_of_place = 0");
    assert_eq!((found.verdict, found.why.as_deref(), &found.objects[..]), (Verdict::NotMet, Some("`B`, `C` don't fit in the hall, as the model's warnings say"), &[1, 2][..]));
    let mut model = model(instances, &["model.out_of_place = 0"]);
    let why = |model: &Model, layout: Option<&Layout>| {
        let found = model.judge_layout_rules(layout).remove(0);
        assert_eq!((found.verdict, found.found), (Verdict::Error, None));
        found.why.unwrap()
    };
    assert!(why(&model, Some(&Layout::default())).starts_with("nothing is known of the hall of `hall 3`"));
    assert!(why(&model, None).starts_with("the layout `hall 3` can't be used"));
    model.layout = None;
    assert!(why(&model, None).starts_with("the model stands in no layout"));
}

#[test]
fn an_mu_classs_size_is_that_of_every_mu_of_it() {
    let source = |class: &str, values: Value| json!([{ "name": "In", "class": "Source", "attributes": { "mu_class": class, "mu_values": values } }]);
    // The class derived from it is one of it.
    let derived = judged(json!([]), "Pallet.length = 1.2 m");
    assert_eq!((derived.verdict, derived.found.as_deref(), derived.why.as_deref()), (Verdict::NotMet, Some("1.2 m, 0.6 m"), Some("`Half pallet`, derived from it, has 0.6 m")));
    assert_eq!(judged(json!([]), "Half pallet.length = 60 cm").verdict, Verdict::Met);
    assert_eq!(judged(json!([]), "Pallet.width = 0.8 m").verdict, Verdict::Met);
    // So is what a Source changes for its own MUs.
    let changed = judged(source("Half pallet", json!({ "width": 0.7 })), "Pallet.width = 800 mm");
    assert_eq!(
        (changed.verdict, changed.found.as_deref(), changed.why.as_deref(), &changed.objects[..]),
        (Verdict::NotMet, Some("0.8 m, 0.7 m"), Some("the Source `In` gives its `Half pallet` 0.7 m"), &[0][..])
    );
    assert!((changed.off_by - 0.1).abs() < 1e-9);
    assert_eq!(judged(source("MU", json!({ "width": 0.7 })), "Pallet.width = 800 mm").verdict, Verdict::Met);
    assert_eq!(judged(json!([]), "Pallet.length <= 1.2 m").verdict, Verdict::Met);
}

#[test]
fn a_requests_rules_are_judged_beside_the_agreed_ones_and_become_agreed() {
    let mut file = file(json!([station("A", 5.0, 5.0, 0.0)]), &["model.curves = 0", "A.mus now <= 1"]);
    file["expectations"][1]["scenarios"] = json!(["Normal"]);
    file["requests"] = json!([{ "id": "r1", "words": "smaller", "agent": "claude-code", "drafts": [{ "id": "small", "text": "model.floor_space_m2 <= 1", "replaces": "e1" }] }]);
    let mut model = load(&file.to_string()).unwrap();
    let found: Vec<(usize, Verdict)> = model.judge_layout_rules(None).iter().map(|judged| (judged.index, judged.verdict)).collect();
    assert_eq!(found, [(0, Verdict::Met), (2, Verdict::NotMet)], "by their place among the model's lines");
    model.answer("r1", Answer::Accept, None, "2026-12-25T10:00:00Z").unwrap();
    assert_eq!((model.expectations[0].text.as_str(), model.expectations[0].scenarios.len()), ("model.floor_space_m2 <= 1", 0));
    assert_eq!(model.check(), []);
    // A scenario goes without asking about them, and renaming one leaves them be.
    model.rename_scenario("Normal", "Usual").unwrap();
    model.expectations.pop();
    model.remove_scenario("Usual").unwrap();
    assert_eq!(model.check(), []);
}

#[test]
fn a_rename_of_the_mu_class_reaches_its_rules() {
    let mut file = file(json!([{ "name": "Pallet", "class": "Press" }]), &["Pallet.length <= 1.2 m", "model.curves = 0", "Pallet.length now <= 1"]);
    // An instance of the class's name is none of the rule's business.
    let mut same = file.clone();
    assert_eq!(rename_in_file(&mut same, Renamed::Instance, "Pallet", "Rack").len(), 1, "the line that can't be read is given back");
    assert_eq!(same["expectations"][0]["text"], "Pallet.length <= 1.2 m");
    let left = rename_in_file(&mut file, Renamed::Class, "Pallet", "Parts/Euro pallet");
    assert_eq!(file["expectations"][0]["text"], "Parts/Euro pallet.length <= 1.2 m");
    assert_eq!(file["expectations"][1]["text"], "model.curves = 0");
    assert_eq!(left.iter().map(|line| line.pointer.as_str()).collect::<Vec<_>>(), ["/expectations/2/text"]);
    let mut model = model(json!([]), &["Pallet.length <= 1.2 m"]);
    model.rename_class("Pallet", "Euro pallet");
    assert_eq!((model.expectations[0].text.as_str(), model.check()), ("Euro pallet.length <= 1.2 m", vec![]));
}

#[test]
fn an_older_files_rule_counts_in_no_scenario_either() {
    let older = json!({
        "format_version": 3,
        "instances": [{ "name": "A", "class": "Station" }],
        "expectations": [{ "id": "straight", "text": "model.curves = 0" }, { "id": "few", "text": "A.mus now <= 1" }]
    });
    let model = load(&older.to_string()).unwrap();
    assert_eq!((model.expectations[0].scenarios.len(), model.expectations[1].scenarios.len()), (0, 1));
    assert_eq!(load(&model.save()).unwrap().expectations, model.expectations);
}

/// Judged after every change, so quick on a large model, and what no rule is about costs nothing.
#[test]
fn every_rule_of_a_large_model_is_judged_quickly() {
    let instances: Vec<Value> = (0..5000)
        .map(|n| {
            let (x, y) = ((n % 100) as f64 * 5.0, (n / 100) as f64 * 5.0);
            if n % 2 == 0 { station(&format!("S{n}"), x, y, 0.0) } else { conveyor(&format!("C{n}"), (x, y, 0.0), 0.0, json!([{ "straight": 1 }, { "arc": { "radius": 1, "angle": 90 } }])) }
        })
        .collect();
    let all = ["model.floor_space_m2 <= 1", "model.cross_conveyors = 0", "model.curves = 0", "model.overlaps = 0", "model.collisions = 0", "model.out_of_place = 0", "Pallet.length = 1 m"];
    let mut model = model(json!(instances), &all);
    let layout = hall();
    let agreed = std::mem::take(&mut model.expectations);
    for line in agreed.iter().map(std::slice::from_ref).chain([&agreed[..]]) {
        model.expectations = line.to_vec();
        let start = std::time::Instant::now();
        let found = model.judge_layout_rules(Some(&layout));
        let took = start.elapsed();
        println!("{:<30} {took:?}", if line.len() == 1 { line[0].text.as_str() } else { "all of them" });
        assert!(found.len() == line.len() && took.as_secs_f64() < 3.0, "{took:?}");
    }
}
