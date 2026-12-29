//! The inspector's attributes: every attribute of an instance with where its value comes from,
//! changed and saved to the model file, each restored on its own, refused while an agent holds the
//! file unless taken over for the one change, instances moved, and the fields that turn text into a model file's
//! values. No window, as in the other UI tests.

use crabsim::{Position, SimTime};
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::State;
use crabsim::Side;
use crabsim_window::attributes::{mu_values_summary, summary, BetweenKind, Form, Names, PlanRow, RepairKind};
use crabsim_window::pick::{Entries, Entry};
use crabsim_window::rule_rows::{Gives, RuleRows};
use crabsim_window::view::Change;
use crabsim_window::workspace::{ModelChange, Refusal, ValueFrom, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A class of press, P1 of it as it is, and P2 setting its own process time and description.
const PRESSES: &str = r#"{"format_version":2,"classes":[
  {"name":"Press","parent":"Station","attributes":{"process_time":"0:05","description":"Hydraulic press"}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"P1","class":"Press","position":{"x":5,"y":2}},
  {"name":"P2","class":"Press","position":{"x":5,"y":-2},"attributes":{"process_time":"0:07","description":"The old one"}},
  {"name":"Out","class":"Drain","position":{"x":10,"y":0}}],"connections":[
  {"from":"In","to":"P1","exit":1,"entrance":1},
  {"from":"In","to":"P2","exit":2,"entrance":1},
  {"from":"P1","to":"Out","exit":1,"entrance":1},
  {"from":"P2","to":"Out","exit":1,"entrance":2}]}"#;

struct Folder(PathBuf);

impl Folder {
    /// `presses.json`, saved by crabsim.
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-attributes-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "presses.json", "text": PRESSES })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(folder: &Folder) -> Workspace {
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("presses.json"));
    workspace
}

/// Names as a list offers them, with nothing beside them.
fn named(names: &[&str]) -> Entries {
    names.iter().map(|&name| Entry::from(name)).collect::<Vec<_>>().into()
}

/// What a form's list or menu offers.
fn offered(form: &Form) -> Vec<&str> {
    let offers = if form.parts.first().is_some_and(|part| !part.offers.is_empty()) { &form.parts[0].offers } else { &form.choices };
    offers.iter().map(|entry| entry.name.as_str()).collect()
}

fn rules(gives: Gives, lines: &[&str]) -> RuleRows {
    RuleRows::from_lines(gives, lines.iter().copied())
}

/// An attribute's value and where it comes from.
fn of(workspace: &Workspace, instance: &str, attribute: &str) -> (Option<Value>, ValueFrom) {
    let attributes = workspace.attributes(instance).unwrap();
    let found = attributes.into_iter().find(|view| view.attribute == attribute).unwrap_or_else(|| panic!("{instance} has no {attribute}"));
    (found.value, found.from)
}

// ---------- Reading and changing ----------

#[test]
fn every_attribute_comes_with_its_value_and_where_it_comes_from() {
    let folder = Folder::new("read");
    let workspace = open(&folder);
    let names: Vec<String> = workspace.attributes("P1").unwrap().into_iter().map(|view| view.attribute).collect();
    assert_eq!(
        names,
        ["process_time", "failures", "starting_mus", "capacity", "start", "load_time", "unload_time", "dimensions", "description", "state_notes", "distribution", "detour", "on_entry", "on_exit", "on_change"],
        "a Station's attributes, in a fixed order"
    );
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!("00:00:05")), ValueFrom::Class("Press".into())));
    assert_eq!(of(&workspace, "P2", "process_time"), (Some(json!("00:00:07")), ValueFrom::Instance));
    assert_eq!(of(&workspace, "P1", "starting_mus"), (Some(json!(0)), ValueFrom::BuiltIn));
    assert_eq!(of(&workspace, "P1", "failures"), (None, ValueFrom::NotSet));
    assert_eq!(of(&workspace, "In", "interval").1, ValueFrom::Instance);
}

#[test]
fn a_changed_attribute_is_saved_to_the_file_and_cuts_inheritance() {
    let folder = Folder::new("set");
    let mut workspace = open(&folder);
    workspace.set_attribute("P1", "process_time", json!("0:30"), false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed), "the window picks up the saved file");
    workspace.apply_pending();
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!("00:00:30")), ValueFrom::Instance));
    let saved = std::fs::read_to_string(folder.0.join("presses.json")).unwrap();
    assert!(saved.contains("00:00:30"), "{saved}");
}

#[test]
fn each_attribute_is_restored_on_its_own() {
    let folder = Folder::new("restore");
    let mut workspace = open(&folder);
    workspace.restore("P2", "process_time", false).unwrap();
    assert_eq!(of(&workspace, "P2", "process_time"), (Some(json!("00:00:05")), ValueFrom::Class("Press".into())), "back to the class's value");
    assert_eq!(of(&workspace, "P2", "description"), (Some(json!("The old one")), ValueFrom::Instance), "the other attribute set on it stays");
}

#[test]
fn a_value_against_the_model_files_rules_is_refused_with_its_message() {
    let folder = Folder::new("invalid");
    let mut workspace = open(&folder);
    let refused = workspace.set_attribute("P1", "process_time", json!("soon"), false).unwrap_err();
    assert!(matches!(&refused, Refusal::Invalid(message) if message.contains("process_time")), "{refused:?}");
    assert_eq!(workspace.check(), None, "nothing was saved");
}

// ---------- Who may change it ----------

#[test]
fn while_an_agent_holds_the_file_a_change_is_refused_unless_taken_over_and_the_agent_keeps_its_right() {
    let folder = Folder::new("agent");
    let mut workspace = open(&folder);
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "presses.json", "goal": "faster presses", "doing": "tuning the presses" })).unwrap();

    let refused = workspace.set_attribute("P1", "process_time", json!("0:30"), false).unwrap_err();
    assert!(matches!(&refused, Refusal::NotEditor(message) if message.contains("tuning the presses")), "names what the agent is doing: {refused:?}");
    workspace.set_attribute("P1", "process_time", json!("0:30"), true).unwrap();
    let editors = agent.call("get_editors", json!({ "path": "presses.json" })).unwrap();
    assert_eq!(editors["files"][0]["editor"], "agent-1", "{editors}");

    let refused = workspace.restore("P2", "description", false).unwrap_err();
    assert!(matches!(refused, Refusal::NotEditor(_)), "a take-over lasts one change");
}

#[test]
fn a_file_changed_outside_crabsim_is_refused_until_adopted() {
    let folder = Folder::new("outside");
    let text = std::fs::read_to_string(folder.0.join("presses.json")).unwrap();
    std::fs::write(folder.0.join("presses.json"), text.replace("Hydraulic press", "Hydraulic press, rebuilt")).unwrap();
    let mut workspace = open(&folder);
    let refused = workspace.set_attribute("P1", "process_time", json!("0:30"), false).unwrap_err();
    assert!(matches!(refused, Refusal::ChangedOutside(_)), "{refused:?}");
    workspace.adopt().unwrap();
    workspace.set_attribute("P1", "process_time", json!("0:30"), false).unwrap();
}

#[test]
fn with_no_model_open_there_are_no_attributes() {
    let folder = Folder::new("none");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.attributes("P1").is_err());
    assert_eq!(workspace.set_attribute("P1", "process_time", json!("0:30"), false), Err(Refusal::NoModel));
}

// ---------- Keeping changes on Reset ----------

fn change(name: &str, secs: u64) -> Change {
    let time = crabsim::time::format_time_exact(SimTime::from_secs(secs));
    Change { object: 0, name: name.into(), attribute: "process_time".into(), value: json!(time), words: time }
}

#[test]
fn changes_kept_on_reset_are_saved_to_the_file_together() {
    let folder = Folder::new("keep");
    let mut workspace = open(&folder);
    workspace.keep_changes(&[change("P1", 30), change("P2", 90)], false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed), "Reset then uses the saved file");
    workspace.apply_pending();
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!("00:00:30")), ValueFrom::Instance));
    assert_eq!(of(&workspace, "P2", "process_time"), (Some(json!("00:01:30")), ValueFrom::Instance));
}

#[test]
fn a_kept_change_of_a_process_time_by_mu_is_its_own_time_and_keeps_its_lines() {
    let folder = Folder::new("keep-lines");
    let mut workspace = open(&folder);
    workspace.set_attribute("P1", "process_time", json!({ "rules": ["when class = MU then 3s"], "default": "0:05" }), false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    workspace.keep_changes(&[change("P1", 30)], false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!({ "rules": ["when class = MU then 3s"], "default": "00:00:30" })), ValueFrom::Instance));
}

#[test]
fn changes_kept_on_reset_are_all_refused_while_an_agent_holds_the_file_unless_taken_over() {
    let folder = Folder::new("keep-agent");
    let mut workspace = open(&folder);
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "presses.json", "goal": "faster presses", "doing": "tuning the presses" })).unwrap();
    let refused = workspace.keep_changes(&[change("P1", 30), change("P2", 90)], false).unwrap_err();
    assert!(matches!(refused, Refusal::NotEditor(_)), "{refused:?}");
    assert_eq!(workspace.check(), None, "nothing was saved, not even the first");
    workspace.keep_changes(&[change("P1", 30), change("P2", 90)], true).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
}

#[test]
fn keeping_no_changes_saves_nothing() {
    let folder = Folder::new("keep-none");
    let mut workspace = open(&folder);
    workspace.keep_changes(&[], false).unwrap();
    assert_eq!(workspace.check(), None);
}

// ---------- Moving ----------

/// Where the open model places an instance.
fn position_of(workspace: &Workspace, instance: &str) -> Position {
    let model = workspace.description();
    let id = (0..model.object_count()).find(|&id| model.name(id) == Some(instance)).unwrap_or_else(|| panic!("no {instance}"));
    model.position(id).expect("placed")
}

#[test]
fn a_moved_instance_is_saved_to_the_file_to_the_centimetre() {
    let folder = Folder::new("move");
    let mut workspace = open(&folder);
    workspace.move_instance("P1", Position { x: 7.123456, y: -0.996, z: 0.0 }, false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed), "the window picks up the saved file");
    workspace.apply_pending();
    assert_eq!(position_of(&workspace, "P1"), Position { x: 7.12, y: -1.0, z: 0.0 });
    assert_eq!(position_of(&workspace, "P2"), Position { x: 5.0, y: -2.0, z: 0.0 }, "nothing else moves");
    let saved = std::fs::read_to_string(folder.0.join("presses.json")).unwrap();
    assert!(saved.contains("7.12") && !saved.contains("7.123"), "{saved}");
}

#[test]
fn while_an_agent_holds_the_file_a_move_is_refused_unless_taken_over() {
    let folder = Folder::new("move-agent");
    let mut workspace = open(&folder);
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "presses.json", "goal": "a tidier hall", "doing": "rearranging the hall" })).unwrap();
    let to = Position { x: 6.0, y: 3.0, z: 0.0 };
    let refused = workspace.move_instance("P1", to, false).unwrap_err();
    assert!(matches!(&refused, Refusal::NotEditor(message) if message.contains("rearranging the hall")), "{refused:?}");
    assert_eq!(workspace.check(), None, "nothing was saved");
    workspace.move_instance("P1", to, true).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(position_of(&workspace, "P1"), to);
    let editors = agent.call("get_editors", json!({ "path": "presses.json" })).unwrap();
    assert_eq!(editors["files"][0]["editor"], "agent-1", "the agent keeps its claim: {editors}");
}

#[test]
fn a_move_in_a_file_changed_outside_crabsim_is_refused_until_adopted() {
    let folder = Folder::new("move-outside");
    let text = std::fs::read_to_string(folder.0.join("presses.json")).unwrap();
    std::fs::write(folder.0.join("presses.json"), text.replace("Hydraulic press", "Hydraulic press, rebuilt")).unwrap();
    let mut workspace = open(&folder);
    let to = Position { x: 6.0, y: 3.0, z: 0.0 };
    let refused = workspace.move_instance("P1", to, false).unwrap_err();
    assert!(matches!(refused, Refusal::ChangedOutside(_)), "{refused:?}");
    assert_eq!(workspace.check(), None, "nothing was saved");
    workspace.adopt().unwrap();
    workspace.move_instance("P1", to, false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(position_of(&workspace, "P1"), to);
}

// ---------- The fields ----------

fn typed(form: &mut Form, texts: &[&str]) {
    for (part, text) in form.parts.iter_mut().zip(texts) {
        part.text = text.to_string();
    }
}

#[test]
fn a_time_field_gives_the_time_typed_or_says_what_is_wrong() {
    let mut form = Form::new("process_time", Some(&json!("00:00:45")));
    assert_eq!(form.parts[0].text, "00:00:45");
    assert!(form.matches(Some(&json!("00:00:45"))));
    typed(&mut form, &["1:30"]);
    assert_eq!(form.value(), Ok(json!("1:30")));
    assert!(!form.matches(Some(&json!("00:00:45"))), "something waits to be applied");
    for any_form in ["300s", "5min", "1.5h", "1d", "300"] {
        typed(&mut form, &[any_form]);
        assert_eq!(form.value(), Ok(json!(any_form)), "the model file reads it and saves it as the window shows time");
    }
    typed(&mut form, &["soon"]);
    assert!(form.value().unwrap_err().contains("isn't a time"));
}

#[test]
fn state_notes_get_a_field_per_state_the_object_can_be_in_and_leave_out_empty_ones() {
    let mut form = Form::state_notes(&[State::Busy, State::Blocked], Some(&json!({ "blocked": "waits for the conveyor" })));
    let fields: Vec<(&str, &str)> = form.parts.iter().map(|part| (part.label.as_str(), part.text.as_str())).collect();
    assert_eq!(fields, [("Busy", ""), ("Blocked", "waits for the conveyor")]);
    assert!(form.matches(Some(&json!({ "blocked": "waits for the conveyor" }))));
    typed(&mut form, &["welding", "  "]);
    assert_eq!(form.value(), Ok(json!({ "busy": "welding" })), "an empty field says nothing");
    assert!(!form.matches(Some(&json!({ "blocked": "waits for the conveyor" }))), "something waits to be applied");
    assert!(Form::state_notes(&[State::Idle], None).matches(None));
}

#[test]
fn a_count_field_takes_only_whole_numbers() {
    let mut form = Form::new("starting_mus", Some(&json!(0)));
    assert_eq!(form.parts[0].text, "0");
    typed(&mut form, &["1"]);
    assert_eq!(form.value(), Ok(json!(1)));
    typed(&mut form, &["-1"]);
    assert!(form.value().is_err());
}

#[test]
fn a_failure_profiles_fields_go_round_from_a_value_and_back() {
    for value in [
        json!({ "availability": "90%", "repair_time": { "erlang": { "mean": "00:01:00", "k": 2 } } }),
        json!({ "availability": "75%", "repair_time": { "constant": "00:02:00" } }),
        json!({ "availability": "99.9%", "repair_time": { "constant": "00:02:00" } }),
        json!({ "availability": "99%", "repair_time": { "uniform": { "min": "00:00:30", "max": "00:01:30" } } }),
        json!({ "availability": "80%", "repair_time": { "normal": { "mean": "00:01:00", "std": "00:00:10" } } }),
    ] {
        let form = Form::new("failure", Some(&value));
        assert_eq!(form.value(), Ok(value.clone()), "{value}");
    }
    let mut form = Form::new("failure", Some(&json!({ "availability": "90%", "repair_time": { "erlang": { "mean": "00:01:00", "k": 2 } } })));
    assert_eq!(form.parts[0].text, "90", "availability as a percentage");
    form.set_repair(RepairKind::Constant);
    assert_eq!(form.value(), Ok(json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" } })), "what was typed stays");
    typed(&mut form, &["101"]);
    assert!(form.value().unwrap_err().contains("100 for one that never fails"));
}

#[test]
fn a_profiles_time_between_failures_goes_round_from_a_value_and_back() {
    for value in [
        json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" }, "time_between_failures": "constant" }),
        json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "erlang": { "k": 3 } } }),
        json!({ "repair_time": { "exponential": { "mean": "00:01:00" } }, "time_between_failures": { "exponential": { "mean": "08:00:00" } } }),
        json!({ "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "uniform": { "min": "01:00:00", "max": "03:00:00" } } }),
        json!({ "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "normal": { "mean": "02:00:00", "std": "00:10:00" } } }),
        json!({ "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "erlang": { "mean": "02:00:00", "k": 2 } } }),
        json!({ "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "constant": "02:00:00" } }),
    ] {
        let form = Form::new("failure", Some(&value));
        assert_eq!(form.value(), Ok(value.clone()), "{value}");
    }
}

#[test]
fn choosing_a_whole_time_between_failures_hides_the_availability_and_a_shape_shows_it_again() {
    let mut form = Form::new("failure", Some(&json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" } })));
    assert_eq!(form.between, Some(BetweenKind::Exponential), "exponential when the file gives none");
    let shown = |form: &Form| form.parts.iter().filter(|part| !part.label.is_empty()).map(|part| part.label.clone()).collect::<Vec<_>>();
    assert_eq!(shown(&form), ["availability", "time"]);
    form.set_between(BetweenKind::Given(RepairKind::Exponential));
    assert_eq!(shown(&form), ["time", "mean"]);
    form.parts[3].text = "8h".into();
    assert_eq!(form.value(), Ok(json!({ "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "exponential": { "mean": "8h" } } })));
    form.set_between(BetweenKind::Erlang);
    assert_eq!(shown(&form), ["availability", "time", "k"]);
    form.parts[3].text = "2".into();
    assert_eq!(form.value(), Ok(json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" }, "time_between_failures": { "erlang": { "k": 2 } } })));
    form.set_between(BetweenKind::Exponential);
    assert_eq!(form.value(), Ok(json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" } })), "the default, left out");
}

#[test]
fn a_repair_time_can_be_exponential_in_the_window() {
    let value = json!({ "availability": "90%", "repair_time": { "exponential": { "mean": "00:01:00" } } });
    let form = Form::new("failure", Some(&value));
    assert_eq!(form.repair, Some(RepairKind::Exponential));
    assert_eq!(form.value(), Ok(value));
    assert!(RepairKind::ALL.contains(&RepairKind::Exponential));
}

#[test]
fn an_explicit_exponential_time_between_failures_waits_for_nothing() {
    let list = json!([{ "name": "Jam", "stream": 0, "availability": "90%", "repair_time": { "constant": "00:01:00" }, "time_between_failures": "exponential" }]);
    assert!(Form::new("failures", Some(&list)).matches(Some(&list)));
}

#[test]
fn failures_are_a_list_of_named_profiles_each_keeping_its_stream() {
    let list = json!([
        { "name": "Tool wear", "stream": 0, "availability": "90%", "repair_time": { "constant": "00:01:00" } },
        { "name": "Jam", "stream": 3, "availability": "80%", "repair_time": { "constant": "00:00:20" } },
    ]);
    let mut form = Form::new("failures", Some(&list));
    assert_eq!(form.value(), Ok(list.clone()));
    assert!(form.matches(Some(&list)));
    form.add_profile();
    let added = &form.profiles.as_ref().unwrap()[2];
    assert_eq!((added.name.as_str(), added.stream), ("Failures", Some(4)), "a free name, and a stream after every other's");
    assert!(!form.matches(Some(&list)), "the new one waits to be applied");
    form.remove_profile(0);
    let value = form.value().unwrap();
    assert_eq!(value[0]["name"], "Jam");
    assert_eq!(value[0]["stream"], 3, "keeps its stream when the one before it goes");
    form.profiles.as_mut().unwrap()[1].name = "Jam".into();
    assert!(form.value().unwrap_err().contains("two failure profiles are named \"Jam\""));
}

#[test]
fn an_older_single_failures_object_reads_as_one_profile_named_failures() {
    let old = json!({ "availability": "90%", "repair_time": { "constant": "00:01:00" } });
    let form = Form::new("failures", Some(&old));
    assert_eq!(form.value(), Ok(json!([{ "name": "Failures", "stream": 0, "availability": "90%", "repair_time": { "constant": "00:01:00" } }])));
}

#[test]
fn no_failures_is_an_empty_list_which_waits_for_nothing_and_a_profile_at_100_percent_is_refused() {
    let mut form = Form::new("failures", None);
    assert_eq!(form.value(), Ok(json!([])));
    assert!(form.matches(None), "untouched, it waits for nothing");
    form.add_profile();
    form.profiles.as_mut().unwrap()[0].form.parts[0].text = "100".into();
    assert!(form.value().unwrap_err().contains("never fails: remove it instead"));
}

#[test]
fn a_list_of_profiles_reads_as_one_line_naming_each() {
    use crabsim_window::attributes::summary;
    let list = json!([
        { "name": "Tool wear", "availability": "90%", "repair_time": { "constant": "00:01:00" } },
        { "name": "Jam", "availability": "80%", "repair_time": { "constant": "00:00:20" } },
    ]);
    assert_eq!(summary(&list), "Tool wear: availability 90%, repair_time 00:01:00; Jam: availability 80%, repair_time 00:00:20");
}

#[test]
fn dimensions_go_round_and_leave_out_no_rotation() {
    let value = json!({ "length": 2.0, "width": 1.5, "height": 1.5 });
    let mut form = Form::new("dimensions", Some(&value));
    assert_eq!(form.value(), Ok(value));
    typed(&mut form, &["3", "1", "2", "90"]);
    assert_eq!(form.value(), Ok(json!({ "length": 3.0, "width": 1.0, "height": 2.0, "rotation_degrees": 90.0 })));
    typed(&mut form, &["wide"]);
    assert!(form.value().is_err());
}

#[test]
fn a_value_reads_as_one_short_line_for_a_class_shown_in_the_inspector() {
    use crabsim_window::attributes::summary;
    assert_eq!(summary(&json!("00:00:45")), "00:00:45");
    assert_eq!(summary(&json!(0)), "0");
    assert_eq!(summary(&json!({ "length": 2.0, "width": 1.5, "height": 1.5 })), "2 × 1.5 × 1.5 m");
    assert_eq!(summary(&json!({ "length": 2.0, "width": 1.0, "height": 1.0, "rotation_degrees": 90.0 })), "2 × 1 × 1 m, turned 90°");
    assert_eq!(summary(&json!({ "availability": "95%", "repair_time": { "constant": "00:01:00" } })), "availability 95%, repair_time 00:01:00");
    assert_eq!(summary(&json!({ "availability": "90%", "repair_time": { "erlang": { "mean": "00:05:00", "k": 2 } } })), "availability 90%, repair_time mean 00:05:00 (Erlang, k 2)");
    assert_eq!(summary(&json!({ "availability": "90%", "repair_time": { "uniform": { "min": "0:10", "max": "0:20" } } })), "availability 90%, repair_time 0:10 to 0:20");
    assert_eq!(summary(&json!({ "availability": "90%", "repair_time": { "normal": { "mean": "1:00", "std": "0:10" } } })), "availability 90%, repair_time mean 1:00 (normal, sd 0:10)");
    assert_eq!(summary(&json!({ "availability": "90%", "repair_time": { "exponential": { "mean": "1:00" } } })), "availability 90%, repair_time mean 1:00 (exponential)");
    assert_eq!(
        summary(&json!({ "availability": "90%", "repair_time": { "constant": "1:00" }, "time_between_failures": "constant" })),
        "availability 90%, repair_time 1:00, time_between_failures constant"
    );
    assert_eq!(
        summary(&json!({ "availability": "90%", "repair_time": { "constant": "1:00" }, "time_between_failures": { "erlang": { "k": 3 } } })),
        "availability 90%, repair_time 1:00, time_between_failures erlang, k 3"
    );
    assert_eq!(
        summary(&json!({ "repair_time": { "constant": "1:00" }, "time_between_failures": { "exponential": { "mean": "8h" } } })),
        "time_between_failures mean 8h (exponential), repair_time 1:00"
    );
    assert_eq!(
        summary(&json!([{ "name": "Jam", "repair_time": { "constant": "1:00" }, "time_between_failures": { "constant": "8h" } }])),
        "Jam: time_between_failures 8h, repair_time 1:00"
    );
    assert_eq!(summary(&json!({ "blocked": "waits for the crane", "failed": "spindle" })), "notes on blocked, failed");
}


// ---------- Distribution ----------

fn with_drains(names: &[&str]) -> Names {
    Names { drains: names.iter().map(|name| name.to_string()).collect(), ..Names::default() }
}

#[test]
fn a_distribution_starts_as_round_robin_and_set_nowhere_matches_it() {
    let form = Form::for_attribute("distribution", None, &[], &with_drains(&["Out"]));
    let choice = form.distribution.clone().unwrap();
    assert!(!choice.weighted);
    assert_eq!(form.value(), Ok(json!("round_robin")));
    assert!(form.matches(None), "nothing waits to be applied");
    assert!(form.matches(Some(&json!("round_robin"))));
}

#[test]
fn a_weighted_distribution_reads_back_what_it_was_given_whatever_the_order_of_its_drains() {
    let given = json!({ "weighted": { "by": "interval", "order": "largest", "rank": "route", "drains": ["B", "A"] } });
    let form = Form::for_attribute("distribution", Some(&given), &[], &with_drains(&["A", "B", "C"]));
    let choice = form.distribution.clone().unwrap();
    assert!(choice.weighted && choice.largest && !choice.successor);
    assert_eq!(choice.by, "interval");
    assert_eq!(choice.drains, vec![("A".into(), true), ("B".into(), true), ("C".into(), false)]);
    assert!(form.matches(Some(&given)));
    assert_eq!(form.value(), Ok(json!({ "weighted": { "by": "interval", "order": "largest", "rank": "route", "drains": ["A", "B"] } })));
}

#[test]
fn choosing_weighted_waits_to_be_applied_with_every_drain_counted_by_default() {
    let mut form = Form::for_attribute("distribution", None, &[], &with_drains(&["Out"]));
    form.distribution.as_mut().unwrap().weighted = true;
    assert!(!form.matches(None));
    assert_eq!(form.value(), Ok(json!({ "weighted": { "by": "process_time", "order": "smallest", "rank": "route" } })), "none ticked counts every Drain");
}

#[test]
fn a_counted_name_that_isnt_a_drain_stays_ticked_so_saving_never_drops_it() {
    let given = json!({ "weighted": { "by": "process_time", "drains": ["Gone"] } });
    let form = Form::for_attribute("distribution", Some(&given), &[], &with_drains(&["Out"]));
    assert_eq!(form.distribution.unwrap().drains, vec![("Out".into(), false), ("Gone".into(), true)]);
}

#[test]
fn a_distribution_reads_as_one_line() {
    assert_eq!(summary(&json!("round_robin")), "round robin");
    assert_eq!(
        summary(&json!({ "weighted": { "by": "process_time", "order": "largest", "rank": "successor", "drains": ["Out"] } })),
        "weighted: successor by process_time, largest first, to Out"
    );
}

// ---------- A Buffer's fields ----------

#[test]
fn a_capacity_is_a_number_from_1_or_no_limit_typed_as_minus_1_or_the_word() {
    let mut form = Form::new("capacity", Some(&json!("unlimited")));
    assert_eq!(form.parts[0].text, "unlimited");
    assert!(form.matches(Some(&json!("unlimited"))));
    for no_limit in ["-1", "unlimited", " Unlimited "] {
        typed(&mut form, &[no_limit]);
        assert_eq!(form.value(), Ok(json!("unlimited")), "{no_limit}");
    }
    typed(&mut form, &["12"]);
    assert_eq!(form.value(), Ok(json!(12)));
    assert!(!form.matches(Some(&json!("unlimited"))), "something waits to be applied");
    for wrong in ["0", "-2", "many", "2.5", ""] {
        typed(&mut form, &[wrong]);
        assert!(form.value().unwrap_err().contains("a whole number from 1, or -1 for no limit"), "{wrong}");
    }
}

#[test]
fn a_histogram_bar_width_is_a_whole_number_from_1_or_empty_for_automatic() {
    let mut form = Form::new("histogram_bar_width", None);
    assert_eq!(form.value(), Ok(json!(null)), "empty is automatic");
    typed(&mut form, &["4"]);
    assert_eq!(form.value(), Ok(json!(4)));
    typed(&mut form, &["Automatic"]);
    assert_eq!(form.value(), Ok(json!(null)));
    for wrong in ["0", "-1", "wide"] {
        typed(&mut form, &[wrong]);
        assert!(form.value().unwrap_err().contains("bar width"), "{wrong}");
    }
}

#[test]
fn a_stations_start_is_one_of_two() {
    let form = Form::new("start", None);
    assert_eq!(offered(&form), ["individual", "batch"]);
    assert_eq!(form.value(), Ok(json!("individual")), "the default until another is chosen");
    let mut form = Form::new("start", Some(&json!("batch")));
    assert!(form.matches(Some(&json!("batch"))));
    form.parts[0].text = "individual".into();
    assert_eq!(form.value(), Ok(json!("individual")));
    assert_eq!(summary(&json!("batch")), "batch");
}

#[test]
fn an_exit_strategy_is_one_of_two_and_a_dwelling_time_a_time() {
    let form = Form::new("exit_strategy", None);
    assert_eq!(offered(&form), ["first_in_first_out", "last_in_first_out"]);
    assert_eq!(form.value(), Ok(json!("first_in_first_out")), "the default until another is chosen");
    let mut form = Form::new("exit_strategy", Some(&json!("last_in_first_out")));
    assert!(form.matches(Some(&json!("last_in_first_out"))));
    form.parts[0].text = "first_in_first_out".into();
    assert!(!form.matches(Some(&json!("last_in_first_out"))));
    assert_eq!(summary(&json!("last_in_first_out")), "last_in_first_out");
    assert_eq!(summary(&json!("unlimited")), "unlimited");

    let mut form = Form::new("dwelling_time", Some(&json!("00:00:30")));
    typed(&mut form, &["2:00"]);
    assert_eq!(form.value(), Ok(json!("2:00")));
    typed(&mut form, &["a while"]);
    assert!(form.value().unwrap_err().contains("isn't a time"));
}

#[test]
fn a_profiles_time_basis_goes_round_and_simulation_time_is_left_out() {
    let list = json!([
        { "name": "Wear", "stream": 0, "time_basis": "processing", "availability": "90%", "repair_time": { "constant": "00:01:00" } },
        { "name": "Jam", "stream": 1, "availability": "80%", "repair_time": { "constant": "00:00:20" } },
    ]);
    let mut form = Form::new("failures", Some(&list));
    assert_eq!(form.value(), Ok(list.clone()));
    form.profiles.as_mut().unwrap()[1].time_basis.text = "working".into();
    assert_eq!(form.value().unwrap()[1]["time_basis"], "working");
    form.add_profile();
    assert!(form.value().unwrap()[2].get("time_basis").is_none(), "a new one counts simulation time");
}

// ---------- MU classes (ADR 0021) ----------

#[test]
fn an_mus_footprint_is_metres_above_0_and_its_booking_point_a_share_of_its_length() {
    let mut length = Form::new("length", Some(&json!(0.6)));
    assert_eq!(length.parts[0].text, "0.6");
    length.parts[0].text = "1.2".into();
    assert_eq!(length.value(), Ok(json!(1.2)));
    length.parts[0].text = "0".into();
    assert!(length.value().unwrap_err().contains("metres above 0"));

    let mut point = Form::new("booking_point", Some(&json!("50%")));
    point.parts[0].text = "50%".into();
    assert!(point.matches(Some(&json!("50%"))), "nothing waits to be applied");
    point.parts[0].text = "100".into();
    assert!(!point.matches(Some(&json!("50%"))));
    assert_eq!(point.value(), Ok(json!("100%")));
    for wrong in ["150", "-1", "rear"] {
        point.parts[0].text = wrong.into();
        assert!(point.value().is_err(), "{wrong}");
    }
}

#[test]
fn a_sources_own_mu_values_are_those_typed_and_none_typed_is_none() {
    let mut form = Form::new("mu_values", Some(&json!({ "width": 0.45 })));
    assert_eq!(form.parts.iter().map(|part| part.text.as_str()).collect::<Vec<_>>(), ["", "0.45", ""]);
    assert_eq!(form.plan.as_ref().map(|plan| plan.rows().len()), Some(0), "no work plan of its own");
    assert!(form.matches(Some(&json!({ "width": 0.45 }))));
    form.parts[2].text = "0".into();
    assert_eq!(form.value(), Ok(json!({ "width": 0.45, "booking_point": "0%" })));
    form.parts[2].text = "50%".into();
    assert!(form.matches(Some(&json!({ "width": 0.45, "booking_point": "50%" }))) && !form.matches(Some(&json!({ "width": 0.45 }))));
    for part in &mut form.parts {
        part.text.clear();
    }
    assert_eq!(form.value(), Ok(Value::Null), "nothing of its own");
    assert_eq!(mu_values_summary(&json!({ "length": 1.2, "booking_point": "0%" })), "length 1.2 m, booking_point 0%");
}

#[test]
fn a_sources_own_work_plan_is_kept_when_its_other_values_change() {
    let plan = json!([{ "at": "Saw", "process_time": "00:00:40" }, { "at": "Out" }]);
    let mut form = Form::new("mu_values", Some(&json!({ "width": 0.45, "work_plan": plan })));
    assert!(form.matches(Some(&json!({ "width": 0.45, "work_plan": plan }))));
    assert_eq!(form.plan.as_ref().unwrap().rows().len(), 2);
    form.parts[1].text = "0.5".into();
    // The same time, written short, which the file saves as 00:00:40 again.
    let kept = json!([{ "at": "Saw", "process_time": "0:40" }, { "at": "Out" }]);
    assert_eq!(form.value(), Ok(json!({ "width": 0.5, "work_plan": kept })), "the plan stays");
}

#[test]
fn a_work_plan_is_a_row_per_step_each_with_its_place_and_its_time_or_none() {
    let plan = json!([{ "at": "Saw", "process_time": "0:40" }, { "at": "Mill" }]);
    let mut form = Form::new("work_plan", Some(&plan));
    let rows = form.plan.as_ref().unwrap().rows();
    assert_eq!(rows, [PlanRow { at: "Saw".into(), time: "0:40".into() }, PlanRow { at: "Mill".into(), time: String::new() }]);
    assert!(form.matches(Some(&plan)));
    assert_eq!(form.value(), Ok(plan.clone()));

    let rows = form.plan.as_mut().unwrap();
    rows.add("Out");
    rows.swap_with_next(0);
    rows.row_mut(0).time = "1:30".into();
    assert_eq!(form.value(), Ok(json!([{ "at": "Mill", "process_time": "1:30" }, { "at": "Saw", "process_time": "0:40" }, { "at": "Out" }])));
    assert!(!form.matches(Some(&plan)), "it waits to be applied");
    form.plan.as_mut().unwrap().remove(2);
    form.plan.as_mut().unwrap().remove(0);
    assert_eq!(form.value(), Ok(json!([{ "at": "Saw", "process_time": "0:40" }])));
}

#[test]
fn a_step_needs_a_place_and_a_time_that_reads_as_one() {
    let mut form = Form::new("work_plan", None);
    assert_eq!(form.value(), Ok(json!([])), "no steps");
    assert!(form.matches(None));
    form.plan.as_mut().unwrap().add("");
    assert!(form.value().unwrap_err().contains("step 1 needs a place"));
    form.plan.as_mut().unwrap().set(0, PlanRow { at: "Saw".into(), time: "soon".into() });
    assert!(form.value().unwrap_err().contains("`soon` isn't a time"));
    assert_eq!(summary(&json!([{ "at": "Saw", "process_time": "0:40" }, { "at": "Out" }])), "Saw 0:40, Out");
}

#[test]
fn a_steps_time_shows_short_to_fit_its_field_and_reads_back_the_same() {
    let saved = json!([{ "at": "Saw", "process_time": "00:00:40" }, { "at": "Mill", "process_time": "01:30:00" }]);
    let form = Form::new("work_plan", Some(&saved));
    let times: Vec<&str> = form.plan.as_ref().unwrap().rows().iter().map(|row| row.time.as_str()).collect();
    assert_eq!(times, ["0:40", "01:30:00"], "under an hour as minutes and seconds");
    assert!(form.matches(Some(&saved)), "nothing waits to be applied");
}

#[test]
fn a_sources_own_work_plan_is_its_rows_and_none_takes_the_mu_classes() {
    let mut form = Form::new("mu_values", Some(&json!({ "width": 0.45 })));
    form.plan.as_mut().unwrap().add("Mill");
    assert_eq!(form.value(), Ok(json!({ "width": 0.45, "work_plan": [{ "at": "Mill" }] })));
    form.plan.as_mut().unwrap().remove(0);
    assert_eq!(form.value(), Ok(json!({ "width": 0.45 })));
    assert_eq!(mu_values_summary(&json!({ "width": 0.45, "work_plan": [{ "at": "Mill" }] })), "width 0.45 m, work_plan Mill");
}

#[test]
fn a_detour_is_typed_completed_from_the_destinations_and_empty_is_none() {
    let names = Names { destinations: named(&["Mills", "Rework"]), ..Names::default() };
    let mut form = Form::for_attribute("detour", None, &[], &names);
    assert_eq!(offered(&form), ["Mills", "Rework"], "what the list offers");
    assert!(form.matches(None));
    assert_eq!(form.value(), Ok(Value::Null), "nothing typed is no detour");
    form.parts[0].text = "Rework".into();
    assert_eq!(form.value(), Ok(json!("Rework")));
    assert!(!form.matches(None));
    assert!(Form::for_attribute("detour", Some(&json!("Rework")), &[], &names).matches(Some(&json!("Rework"))));
}

#[test]
fn a_cross_conveyors_exits_are_each_sides_names_added_and_removed() {
    let names = Names { destinations: named(&["Mill", "Paint", "Out"]), ..Names::default() };
    let given = json!({ "left": ["Out", "Mill"], "right": ["Gone"] });
    let mut form = Form::for_attribute("exits", Some(&given), &[], &names);
    assert_eq!(form.choices, names.destinations, "what the lists offer");
    let exits = form.exits.as_ref().unwrap();
    assert_eq!(exits.sides.iter().map(|(side, _)| *side).collect::<Vec<_>>(), Side::ALL);
    assert_eq!(exits.listed(Side::Left), "Out, Mill", "in the file's order");
    assert_eq!(exits.listed(Side::Right), "Gone", "a name that isn't a destination stays");
    assert_eq!(exits.listed(Side::Front), "none");
    assert!(form.matches(Some(&given)));

    let exits = form.exits.as_mut().unwrap();
    let front = Side::ALL.iter().position(|&side| side == Side::Front).unwrap();
    assert!(exits.add(front, "Paint".into()));
    assert!(!exits.add(front, "Paint".into()), "already listed");
    let right = Side::ALL.iter().position(|&side| side == Side::Right).unwrap();
    exits.remove(right, 0);
    assert!(!form.matches(Some(&given)));
    assert_eq!(form.value(), Ok(json!({ "front": ["Paint"], "left": ["Out", "Mill"] })));

    let none = Form::for_attribute("exits", None, &[], &names);
    assert_eq!(none.value(), Ok(json!({})));
    assert!(none.matches(None) && none.matches(Some(&json!({ "left": [] }))), "no exits listed is none");
    assert_eq!(summary(&given), "left: Out, Mill; right: Gone");
}

#[test]
fn a_cross_conveyors_switch_and_release_times_are_times() {
    let mut form = Form::new("switch_time", Some(&json!("00:00:02")));
    assert_eq!(form.value(), Ok(json!("00:00:02")));
    form.parts[0].text = "later".into();
    assert!(form.value().unwrap_err().contains("isn't a time"));
    let mut release = Form::new("release_time", None);
    release.parts[0].text = "1.5".into();
    assert_eq!(release.value(), Ok(json!("1.5")));
}

#[test]
fn a_sources_mu_class_is_chosen_from_the_models_mu_classes() {
    let mut form = Form::for_attribute("mu_class", Some(&json!("MU")), &[], &Names { mu_classes: named(&["MU", "Tote"]), ..Names::default() });
    assert_eq!(offered(&form), ["MU", "Tote"]);
    assert!(form.matches(Some(&json!("MU"))), "the names offered aren't part of the value");
    form.parts[0].text = "Tote".into();
    assert_eq!(form.value(), Ok(json!("Tote")));
    assert!(!form.matches(Some(&json!("MU"))));
}

#[test]
fn rules_read_back_as_one_line_each_with_their_default_and_none_written_is_refused() {
    let given = json!({ "rules": ["when class = Frame then to A", "otherwise default"], "default": { "weighted": { "by": "process_time", "order": "smallest", "rank": "route" } } });
    let form = Form::for_attribute("distribution", Some(&given), &[], &with_drains(&["Out"]));
    let choice = form.distribution.clone().unwrap();
    assert_eq!(choice.rules, Some(rules(Gives::Object, &["when class = Frame then to A", "otherwise default"])));
    assert!(choice.weighted, "the default is what follows");
    assert_eq!(form.value(), Ok(given.clone()));
    assert!(form.matches(Some(&given)));
    // Round robin as their default is left out.
    let mut form = Form::for_attribute("distribution", None, &[], &with_drains(&["Out"]));
    form.distribution.as_mut().unwrap().rules = Some(rules(Gives::Object, &["otherwise to A", ""]));
    assert_eq!(form.value(), Ok(json!({ "rules": ["otherwise to A"] })));
    form.distribution.as_mut().unwrap().rules = Some(rules(Gives::Object, &["  "]));
    assert!(form.value().is_err());
    assert_eq!(summary(&given), "rules: when class = Frame then to A and 1 more; else weighted: route by process_time, smallest first");
}

#[test]
fn a_process_time_by_mu_reads_back_as_its_lines_and_its_own_time_and_is_saved_and_shown() {
    let given = json!({ "rules": ["when class = Frame then 30s", "otherwise default"], "default": "00:00:20" });
    let mut form = Form::for_attribute("process_time", Some(&given), &[], &with_drains(&[]));
    assert_eq!(form.time_rules, Some(rules(Gives::Time, &["when class = Frame then 30s", "otherwise default"])));
    assert_eq!(form.parts[0].text, "00:00:20", "the field is its own time");
    assert_eq!(form.value(), Ok(given.clone()));
    assert!(form.matches(Some(&given)));
    // Unticked, one time for every MU; no line written is refused.
    form.time_rules = None;
    assert_eq!(form.value(), Ok(json!("00:00:20")));
    form.time_rules = Some(rules(Gives::Time, &[" "]));
    assert!(form.value().is_err());
    let plain = Form::for_attribute("process_time", Some(&json!("00:00:20")), &[], &with_drains(&[]));
    assert_eq!(plain.time_rules, None);
    assert_eq!(summary(&given), "rules: when class = Frame then 30s and 1 more; else its own 00:00:20");

    // Saved through the workspace, and read back with where it comes from.
    let folder = Folder::new("time-rules");
    let mut workspace = open(&folder);
    workspace.set_attribute("P1", "process_time", json!({ "rules": ["otherwise 9s"], "default": "0:30" }), false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!({ "rules": ["otherwise 9s"], "default": "00:00:30" })), ValueFrom::Instance));
    workspace.set_attribute("P1", "process_time", json!({ "rules": ["otherwise 90"], "default": "300s" }), false).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    assert_eq!(of(&workspace, "P1", "process_time"), (Some(json!({ "rules": ["otherwise 90s"], "default": "00:05:00" })), ValueFrom::Instance), "any form, saved in each place's own");
    let refused = workspace.set_attribute("P1", "process_time", json!({ "rules": ["otherwise soon"], "default": "0:30" }), false).unwrap_err();
    assert!(matches!(&refused, Refusal::Invalid(message) if message.contains("isn't a time")), "{refused:?}");
}

#[test]
fn code_reads_as_its_function_and_values() {
    use crabsim_window::attributes::summary;
    let distribution = serde_json::json!({"code": {"function": "routing.every_nth", "with": {"n": 3, "left": "Left"}}, "default": "round_robin"});
    assert_eq!(summary(&distribution), "code: routing.every_nth with n 3, left Left; else round robin");
    assert_eq!(summary(&serde_json::json!({"function": "routing.pass"})), "routing.pass");
}

#[test]
fn an_indexing_tables_places_are_a_row_each() {
    let places = json!([{ "process_time": "0" }, { "process_time": "40s" }, { "process_time": "0:05" }]);
    let mut form = Form::new("places", Some(&places));
    assert_eq!(form.value(), Ok(places.clone()));
    assert_eq!(summary(&places), "0, 40s, 0:05");
    let rows = form.entries.as_mut().unwrap();
    rows.add();
    assert!(form.unfinished(), "a new row has nothing in it yet");
    form.entries.as_mut().unwrap().rows[3][0].text = "soon".into();
    let wrong = form.value().unwrap_err();
    assert!(wrong.contains("place 4") && wrong.contains("`soon` isn't a time"), "{wrong}");
    form.entries.as_mut().unwrap().remove(3);
    form.entries.as_mut().unwrap().swap_with_next(0);
    assert_eq!(form.value(), Ok(json!([{ "process_time": "40s" }, { "process_time": "0" }, { "process_time": "0:05" }])));
    assert_eq!(Form::new("unload_place", Some(&json!(3))).value(), Ok(json!(3)));
}

#[test]
fn a_cross_conveyors_turns_are_a_tick_for_each_side() {
    let turns = json!(["left", "right"]);
    let mut form = Form::new("turns", Some(&turns));
    let ticked: Vec<&str> = form.parts.iter().filter(|part| part.text == "true").map(|part| part.label.as_str()).collect();
    assert_eq!((form.parts.len(), ticked), (Side::ALL.len(), vec!["left", "right"]));
    assert!(form.matches(Some(&turns)));
    assert_eq!(summary(&turns), "left, right");
    form.parts.iter_mut().for_each(|part| part.text = "false".into());
    assert_eq!(form.value(), Ok(json!([])));
    assert_eq!(Form::new("turn_time", Some(&json!("3"))).value(), Ok(json!("3")));
}
