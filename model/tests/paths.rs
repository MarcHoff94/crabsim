//! Classes named by their path, in folders (ADR 0040, spec issue 339, PR M1): a class's name is
//! its folders and its own name joined by `/`, read everywhere a line names a class, saved as it
//! was, with empty folders kept; `/` and `@` reserved in names; a built-in class refined only by
//! its bare name at the root; a top-level folder never named like a used library; and moving a
//! class, which is renaming it, reaching every line that names it.

use crabsim::{ModelDescription, Recording, SimTime, SimulationRun};
use crabsim_model::expect::Check;
use crabsim_model::rules::{Line, TimeLine};
use crabsim_model::{folder_of, load, own_name, Problem};
use serde_json::{json, Value};

/// Frames and totes from two Sources into Mill, whose time is by MU class, then routed by class
/// to Weld 1, a class of welding Stations, or Packing, into Shipping. `frame`, `tote` and
/// `welding` name the classes, with or without folders.
fn line(frame: &str, tote: &str, welding: &str) -> Value {
    json!({
        "format_version": 3,
        "classes": [
            { "name": frame, "parent": "MU", "attributes": { "length": 1.2, "work_plan": [{ "at": welding }, { "at": "Shipping" }] } },
            { "name": tote, "parent": "MU" },
            { "name": welding, "parent": "Station", "attributes": { "process_time": "10" } }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "100", "mu_class": frame } },
            { "name": "Totes", "class": "Source", "attributes": { "interval": "70", "mu_class": tote } },
            { "name": "Mill", "class": "Station", "attributes": {
                "process_time": { "rules": [format!("when class = {frame} then 30s")], "default": "20" },
                "distribution": { "rules": [format!("when class = {tote} then to Packing")], "default": "round_robin" }
            } },
            { "name": "Weld 1", "class": welding },
            { "name": "Packing", "class": "Station", "attributes": { "process_time": "5" } },
            { "name": "Shipping", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Mill", "exit": 1, "entrance": 1 },
            { "from": "Totes", "to": "Mill", "exit": 1, "entrance": 2 },
            { "from": "Mill", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Packing", "exit": 2, "entrance": 1 },
            { "from": "Weld 1", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Packing", "to": "Shipping", "exit": 1, "entrance": 2 }
        ],
        "expectations": [
            { "id": "e1", "text": format!("every {welding}.working_share since start <= 100%") },
            { "id": "e2", "text": format!("Weld 1.entering_mu.class = {frame}") },
            { "id": "e3", "text": format!("{frame}.mus always <= 50") }
        ]
    })
}

fn run_for(description: &ModelDescription, length: SimTime) -> Vec<crabsim::Occurrence> {
    let mut run: SimulationRun = description.build(1);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(length).unwrap());
    occurrences
}

fn problems(model: Value) -> Vec<Problem> {
    load(&model.to_string()).expect_err("a model with problems")
}

#[track_caller]
fn has_problem(model: Value, pointer: &str, part: &str) {
    let found = problems(model);
    assert!(found.iter().any(|problem| problem.pointer == pointer && problem.message.contains(part)), "no problem at {pointer} saying {part:?} in {found:#?}");
}

// ---------- Paths ----------

#[test]
fn a_class_s_own_name_is_its_path_s_last_part() {
    assert_eq!(own_name("Welding/Robots/Robot cell"), "Robot cell");
    assert_eq!(folder_of("Welding/Robots/Robot cell"), Some("Welding/Robots"));
    assert_eq!(own_name("Robot cell"), "Robot cell");
    assert_eq!(folder_of("Robot cell"), None);
}

#[test]
fn classes_in_folders_read_save_and_run_as_the_same_classes_at_the_root() {
    let in_folders = line("Parts/Frames/Frame", "Parts/Tote", "Welding/Spot welding");
    let model = load(&in_folders.to_string()).expect("a model whose classes sit in folders");
    assert_eq!(model.folders(), ["Parts", "Parts/Frames", "Welding"]);
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model, "a path saves as it was read");
    assert!(!saved.contains("\"folders\""), "the folders classes name aren't listed");

    let at_root = load(&line("Frame", "Tote", "Spot welding").to_string()).unwrap();
    assert_eq!(model.chain("Parts/Frames/Frame").unwrap().1, "MU");
    assert!(model.is_mu_class("Parts/Tote"));
    let length = SimTime::from_secs(3_600);
    assert_eq!(run_for(&model.to_description(), length), run_for(&at_root.to_description(), length), "a path changes nothing in a run");
}

#[test]
fn a_folder_with_nothing_in_it_is_kept_and_one_a_class_names_is_left_out() {
    let mut file = line("Parts/Frame", "Tote", "Welding/Spot welding");
    file["folders"] = json!(["Welding/Robots", "Parts", "Welding", "Fixtures", "Fixtures"]);
    let model = load(&file.to_string()).unwrap();
    assert_eq!(model.folders(), ["Fixtures", "Parts", "Welding", "Welding/Robots"]);
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["folders"], json!(["Fixtures", "Welding/Robots"]), "only the folders nothing else names, once each, sorted");
    assert_eq!(load(&saved.to_string()).unwrap().folders(), model.folders());
}

// ---------- What a name can't be ----------

#[test]
fn an_instance_s_name_can_t_hold_a_slash_or_an_at_and_a_rename_is_offered() {
    let mut file = line("Frame", "Tote", "Welding");
    file["instances"][3]["name"] = json!("Weld/1");
    file["connections"][2]["to"] = json!("Weld/1");
    file["connections"][4]["from"] = json!("Weld/1");
    file["expectations"][1]["text"] = json!("Weld/1.entering_mu.class = Frame");
    has_problem(file.clone(), "/instances/3/name", "rename it, such as to `Weld-1`");
    file["instances"][3]["name"] = json!("Weld@1");
    has_problem(file, "/instances/3/name", "`@` is kept for naming a library's kept version");
}

#[test]
fn a_path_s_parts_are_names_and_at_is_reserved() {
    has_problem(line("Parts//Frame", "Tote", "Welding"), "/classes/0/name", "has an empty part");
    has_problem(line("/Frame", "Tote", "Welding"), "/classes/0/name", "has an empty part");
    has_problem(line("Parts/", "Tote", "Welding"), "/classes/0/name", "has an empty part");
    has_problem(line("Parts /Frame", "Tote", "Welding"), "/classes/0/name", "starting or ending with spaces");
    has_problem(line("conveyors@3/Frame", "Tote", "Welding"), "/classes/0/name", "`@` is kept");
    has_problem(line("Frame", "Tote", " Welding"), "/classes/2/name", "a name can't start or end with spaces");
}

#[test]
fn a_folder_is_a_sound_path_and_never_a_class_s() {
    let mut file = line("Parts/Frame", "Tote", "Welding");
    file["folders"] = json!(["", "Robots//Arms", "Fixtures@2", "Tote"]);
    has_problem(file.clone(), "/folders/0", "can't be empty");
    has_problem(file.clone(), "/folders/1", "has an empty part");
    has_problem(file.clone(), "/folders/2", "`@` is kept");
    has_problem(file.clone(), "/folders/3", "`Tote` is a class: a class and a folder can't share a path");
    file["folders"] = json!([7]);
    has_problem(file, "/folders/0", "this should be text");
}

#[test]
fn a_class_and_a_folder_can_t_share_a_path() {
    let mut file = line("Welding/Frame", "Tote", "Welding");
    file["classes"][0]["parent"] = json!("MU");
    has_problem(file, "/classes/2/name", "`Welding` is a folder too, holding classes");
}

#[test]
fn only_a_built_in_s_bare_name_at_the_root_refines_it() {
    let mut file = line("Frame", "Tote", "Welding");
    file["classes"].as_array_mut().unwrap().push(json!({ "name": "Cells/Station", "attributes": { "process_time": "5" } }));
    has_problem(file.clone(), "/classes/3", "a class in a folder never refines the built-in class `Station`, which only `Station` at a model's root does, so `Cells/Station` needs a parent");
    // With a parent it is a class like any other.
    file["classes"][3]["parent"] = json!("Station");
    file["instances"][4]["class"] = json!("Cells/Station");
    let model = load(&file.to_string()).expect("a class named like a built-in, in a folder, with a parent");
    assert!(!model.class("Cells/Station").unwrap().refines_built_in());
}

#[test]
fn a_top_level_folder_can_t_be_named_like_a_library_the_model_uses() {
    let mut file = line("sorting/Frame", "Tote", "Welding");
    file["libraries"] = json!({ "sorting": 2 });
    has_problem(file.clone(), "/classes/0/name", "the model uses the library `sorting`");
    file["classes"][0]["name"] = json!("Parts/sorting/Frame");
    file["instances"][0]["attributes"]["mu_class"] = json!("Parts/sorting/Frame");
    let names_frame = |text: &str| text.replace("sorting/Frame", "Parts/sorting/Frame");
    file["classes"][0]["attributes"]["work_plan"] = json!([{ "at": "Welding" }, { "at": "Shipping" }]);
    file["instances"][2]["attributes"]["process_time"]["rules"][0] = json!(names_frame("when class = sorting/Frame then 30s"));
    file["expectations"][1]["text"] = json!(names_frame("Weld 1.entering_mu.class = sorting/Frame"));
    file["expectations"][2]["text"] = json!(names_frame("sorting/Frame.mus always <= 50"));
    load(&file.to_string()).expect("only a folder at the root clashes with a library");
    file["classes"][0]["name"] = json!("Frame");
    file["folders"] = json!(["sorting"]);
    has_problem(file, "/folders/0", "the model uses the library `sorting`");
}

// ---------- Moving is renaming ----------

#[test]
fn moving_a_class_into_a_folder_reaches_every_line_naming_it() {
    // A rule's `to` names a successor, an instance, so only its conditions name classes.
    let rule = Line::parse("when class = Frame and mu.load.Frame >= 1 and step = Welding then to Weld 1").unwrap();
    assert_eq!(rule.renamed("Frame", "Parts/Frame", true).unwrap().text(), "when class = Parts/Frame and mu.load.Parts/Frame >= 1 and step = Welding then to Weld 1");
    assert_eq!(rule.renamed("Welding", "Cells/Welding", true).unwrap().text(), "when class = Frame and mu.load.Frame >= 1 and step = Cells/Welding then to Weld 1");
    let time = TimeLine::parse("when step = Welding and class = Parts/Frame then 30s").unwrap();
    assert_eq!(time.renamed("Parts/Frame", "Parts/Big/Frame", true).unwrap().text(), "when step = Welding and class = Parts/Big/Frame then 30s");
    assert_eq!(time.renamed("Welding", "Cells/Welding", true).unwrap().text(), "when step = Cells/Welding and class = Parts/Frame then 30s");
    let entering = Check::parse("every Welding.entering_mu.class in Frame, Tote").unwrap();
    assert_eq!(entering.renamed("Welding", "Cells/Welding", true).unwrap().text(), "every Cells/Welding.entering_mu.class in Frame, Tote");
    assert_eq!(entering.renamed("Frame", "Parts/Frame", true).unwrap().text(), "every Welding.entering_mu.class in Parts/Frame, Tote");
    let mus = Check::parse("Frame.mus always <= 50").unwrap();
    assert_eq!(mus.renamed_mu_class("Frame", "Parts/Frame").unwrap().text(), "Parts/Frame.mus always <= 50");
    let needed = Check::parse("Welding.count = needed for 60/h, 30% Frame ± 2%").unwrap();
    assert_eq!(needed.renamed("Welding", "Cells/Welding", true).unwrap().text(), "Cells/Welding.count = needed for 60/h, 30% Frame ± 2%");
    assert_eq!(needed.renamed("Frame", "Parts/Frame", true).unwrap().text(), "Welding.count = needed for 60/h, 30% Parts/Frame ± 2%");
}
