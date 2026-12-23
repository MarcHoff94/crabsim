//! The "needed" line (spec issue 255, ADR 0030 amended): `Weld.count = needed for 60/h, 30% Frame
//! ± 2%`, read and written canonical with errors at their character, how many Stations the rate and
//! mix need, the verdict naming both mixes when the mix reaching the Stations drifts, and the mix
//! the model sends there worked out without a run.

use crabsim::SimTime;
use crabsim_model::expect::{self, Check, Verdict};
use crabsim_model::load;
use crabsim_model::needed::Reach;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Frames every `frames` seconds and Doors every 100 s into Weld 1, then Out. A Weld works a Frame
/// 90 s and anything else 30 s. `more` adds instances, `lines` are the expectations.
fn line(frames: u32, more: Value, lines: Value) -> String {
    let mut instances = vec![
        json!({ "name": "Frames", "class": "Source", "attributes": { "interval": frames.to_string(), "mu_class": "Frame" } }),
        json!({ "name": "Doors", "class": "Source", "attributes": { "interval": "100", "mu_class": "Door" } }),
        json!({ "name": "Weld 1", "class": "Weld" }),
        json!({ "name": "Out", "class": "Drain" }),
    ];
    instances.extend(more.as_array().cloned().unwrap_or_default());
    let mut connections = vec![
        json!({ "from": "Frames", "to": "Weld 1", "exit": 1, "entrance": 1 }),
        json!({ "from": "Doors", "to": "Weld 1", "exit": 1, "entrance": 2 }),
        json!({ "from": "Weld 1", "to": "Out", "exit": 1, "entrance": 1 }),
    ];
    if instances.iter().any(|instance| instance["name"] == "Weld 2") {
        connections[0] = json!({ "from": "Frames", "to": "Weld 2", "exit": 1, "entrance": 1 });
        connections[1] = json!({ "from": "Doors", "to": "Weld 1", "exit": 1, "entrance": 1 });
        connections.push(json!({ "from": "Weld 2", "to": "Out", "exit": 1, "entrance": 2 }));
    }
    json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU" },
            { "name": "Door", "parent": "MU" },
            { "name": "Weld", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 90s"], "default": "30" } } }
        ],
        "instances": instances,
        "connections": connections,
        "expectations": lines
    })
    .to_string()
}

#[test]
fn a_needed_line_reads_and_writes_back_in_its_canonical_form() {
    for (typed, canonical) in [
        ("Weld.count = needed for 60/h, 30% Frame", "Weld.count = needed for 60/h, 30% Frame"),
        ("Weld.count   =  needed   for 1/min,30% Frame ,  20.0% Door ±2%", "Weld.count = needed for 1/min, 30% Frame, 20% Door ± 2%"),
        ("Spot welding.count = needed for 1440/d", "Spot welding.count = needed for 1440/d"),
    ] {
        let check = Check::parse(typed).unwrap_or_else(|error| panic!("{typed}: {error}"));
        assert!(check.is_needed());
        assert_eq!(check.text(), canonical);
        assert_eq!(Check::parse(canonical).unwrap(), check);
    }
    let check = Check::parse("Weld.count = needed for 60/h, 30% Frame ± 2%").unwrap();
    assert!((check.drift() - 0.02).abs() < 1e-12);
    assert!((Check::parse("Weld.count = needed for 60/h").unwrap().drift() - 0.05).abs() < 1e-12, "5 points by default");
    // Renaming the class or an MU class renames them in the line.
    assert_eq!(check.renamed("Frame", "Panel", true).unwrap().text(), "Weld.count = needed for 60/h, 30% Panel ± 2%");
    assert_eq!(check.renamed("Weld", "Joining", true).unwrap().text(), "Joining.count = needed for 60/h, 30% Frame ± 2%");
    assert!(check.renamed("Weld", "Weld 9", false).is_none(), "an instance isn't its subject");
}

#[test]
fn a_needed_line_that_cant_be_read_says_at_which_character() {
    for (typed, at, says) in [
        ("Weld.count = needed 60/h", 21, "needed for"),
        ("Weld.count >= needed for 60/h", 12, "= needed for"),
        ("Weld.count = needed for 60, 30% Frame", 25, "rate"),
        ("Weld.count = needed for 60/h, 70% Frame, 40% Door", 42, "more than 100%"),
        ("Weld.count = needed for 60/h, Frame", 31, "percentage and an MU class"),
        ("Weld.count = needed for 60/h, 30% Frame, 10% Frame", 42, "has a share already"),
        ("Weld.count = needed for 60/h ±", 31, "tolerance"),
        ("every Weld.count = needed for 60/h", 1, "without `every`"),
    ] {
        let error = Check::parse(typed).expect_err(typed);
        assert_eq!(error.at, at, "{typed}: {error}");
        assert!(error.message.contains(says), "{typed}: {error}");
    }
}

#[test]
fn the_model_works_out_how_many_stations_the_rate_and_mix_need() {
    // The spec's example: Frames 90 s and Doors 30 s at 30% Frame give a mean of 48 s; 60/h is
    // 0.8 of a Station, so 1.
    let model = load(&line(300, json!([]), json!([]))).unwrap();
    let check = Check::parse("Weld.count = needed for 60/h, 30% Frame").unwrap();
    let expect::Target::Needed(needed) = &check.target else { panic!() };
    let figures = model.needed_figures("Weld", needed).unwrap();
    assert!((figures.mean_time - 48.0).abs() < 1e-9, "{figures:?}");
    assert_eq!((figures.count, figures.needed, figures.capacity), (1, 1, 1));
    assert_eq!(figures.rest_name, "Door", "the one other class reaching Weld");
    assert_eq!(figures.working(needed), "60/h × 48s mean ÷ capacity 1 = 0.8, so 1");
    // 200/h at a capacity of 2: 200 × 48 s ÷ 2 = 1.33 Stations, so 2.
    let check = Check::parse("Weld.count = needed for 200/h, 30% Frame").unwrap();
    let expect::Target::Needed(needed) = &check.target else { panic!() };
    let mut file: Value = serde_json::from_str(&line(300, json!([]), json!([]))).unwrap();
    file["classes"][2]["attributes"]["capacity"] = json!(2);
    let figures = load(&file.to_string()).unwrap().needed_figures("Weld", needed).unwrap();
    assert_eq!((figures.capacity, figures.needed), (2, 2));
    // Only Doors, 30 s each: 120/h is exactly one Station.
    let check = Check::parse("Weld.count = needed for 120/h, 0% Frame").unwrap();
    let expect::Target::Needed(needed) = &check.target else { panic!() };
    assert_eq!(model.needed_figures("Weld", needed).unwrap().needed, 1);
}

#[test]
fn a_needed_line_is_checked_against_the_model() {
    let problems = |text: &str| load(&line(300, json!([]), json!([{ "id": "e1", "text": text }]))).err().map(|problems| problems.iter().map(|problem| problem.message.clone()).collect::<Vec<_>>().join("; "));
    assert_eq!(problems("Weld.count = needed for 60/h, 30% Frame"), None);
    assert!(problems("Weld.count = needed for 60/h, 30% Lid").unwrap().contains("`Lid` isn't an MU class"));
    assert!(problems("Weld 1.count = needed for 60/h").unwrap().contains("is an instance"));
    assert!(problems("Drain.count = needed for 60/h").unwrap().contains("isn't a class of Stations"));
}

/// Runs the model's lines as a check does, deterministically for a day, watching what they name,
/// and judges them.
fn judged(text: &str) -> Vec<expect::Judgement> {
    let model = load(text).unwrap();
    let bound = model.bound_expectations();
    let watches = model.entry_watches(&bound);
    let mut run = model.to_description().build_deterministic(0);
    run.watch(watches.list.clone());
    run.init().unwrap();
    let length = SimTime::from_secs(86_400);
    run.advance_to(length).unwrap();
    let observed = expect::observe(&bound, &run.state(), &BTreeMap::new(), SimTime::ZERO, length, &watches);
    bound.iter().zip(&observed).map(|(bound, observed)| expect::judge(bound, std::slice::from_ref(observed), true, length)).collect()
}

#[test]
fn a_needed_line_is_met_with_as_many_stations_as_needed_and_the_lines_mix() {
    // Frames every 300 s and Doors every 100 s: 25% Frames, 48/h, 45 s on average, 0.6 of a Weld.
    let lines = json!([{ "id": "e1", "text": "Weld.count = needed for 48/h, 25% Frame" }]);
    let [judgement] = &judged(&line(300, json!([]), lines))[..] else { panic!() };
    assert_eq!(judgement.verdict, Verdict::Met, "{judgement:?}");
    assert_eq!(judgement.advice, None);
}

#[test]
fn a_needed_line_is_not_met_when_the_mix_drifts_and_names_both_mixes() {
    // Frames every 200 s: a third of the MUs reaching Weld, 8 points off the line's 25%.
    let lines = json!([{ "id": "e1", "text": "Weld.count = needed for 48/h, 25% Frame" }, { "id": "e2", "text": "Weld.count = needed for 48/h, 25% Frame ± 10%" }]);
    let judged = judged(&line(200, json!([]), lines));
    assert_eq!(judged[0].verdict, Verdict::NotMet, "{:?}", judged[0]);
    let advice = judged[0].advice.clone().unwrap();
    assert!(advice.contains("the mix entering Weld was 33.33% Frame, 66.67% Door, the line's is 25% Frame, 75% Door"), "{advice}");
    assert_eq!(judged[1].verdict, Verdict::Met, "within 10 points: {:?}", judged[1]);
}

#[test]
fn a_needed_line_is_not_met_with_more_stations_than_needed_and_bounds_say_so() {
    // A second Weld for the Frames: 2 Stations, 1 needed.
    let lines = json!([{ "id": "e1", "text": "Weld.count = needed for 48/h, 25% Frame" }]);
    let text = line(300, json!([{ "name": "Weld 2", "class": "Weld" }]), lines);
    let [judgement] = &judged(&text)[..] else { panic!() };
    assert_eq!(judgement.verdict, Verdict::NotMet);
    assert!(judgement.advice.as_deref().unwrap().contains("Weld has 2 Stations, 1 needed: 48/h × 45s mean ÷ capacity 1 = 0.6, so 1"), "{judgement:?}");
    let bounds = load(&text).unwrap().scenario_bounds("Without breakdowns");
    assert!(bounds.iter().any(|bound| bound.message.contains("it can't be met: Weld has 2, 1 needed")), "{bounds:?}");
}

#[test]
fn the_mix_the_model_sends_to_a_class_is_worked_out_without_a_run() {
    let model = load(&line(300, json!([]), json!([]))).unwrap();
    let mix = model.mix_reaching("Weld");
    assert!(mix.settled);
    assert_eq!(mix.mix, vec![("Frame".to_string(), 12.0), ("Door".to_string(), 36.0)]);
    assert!((mix.share(Some("Frame"), &[]) - 0.25).abs() < 1e-12);
    assert!((mix.share(None, &["Frame"]) - 0.75).abs() < 1e-12);
    assert!(mix.sources.iter().all(|source| source.reach == Reach::Always));

    // Spares go to Weld 1 or straight Out, by turns: how many reach Weld only the run tells.
    let mut file: Value = serde_json::from_str(&line(300, json!([{ "name": "Spares", "class": "Source", "attributes": { "interval": "600" } }]), json!([]))).unwrap();
    let connections = file["connections"].as_array_mut().unwrap();
    connections.push(json!({ "from": "Spares", "to": "Weld 1", "exit": 1, "entrance": 3 }));
    connections.push(json!({ "from": "Spares", "to": "Out", "exit": 2, "entrance": 2 }));
    let model = load(&file.to_string()).unwrap();
    let mix = model.mix_reaching("Weld");
    assert!(!mix.settled);
    let spares = mix.sources.iter().find(|source| source.source == "Spares").unwrap();
    assert_eq!((spares.reach, spares.mu_class.as_str()), (Reach::Sometimes, "MU"));
    assert_eq!(mix.rate(), 48.0, "only what surely reaches Weld");
}
