//! The groups an object window splits its attributes into, folded until opened, with what each
//! header says and the key that steps through them. No window.

use crabsim_window::groups::{group_of, grouped, set_here, summary, Folds, Group, SUMMARY_LENGTH};
use crabsim_window::workspace::{AttributeView, ValueFrom};
use serde_json::{json, Value};

fn view(attribute: &str, value: Option<Value>, from: ValueFrom) -> AttributeView {
    AttributeView { attribute: attribute.to_string(), value, from }
}

/// A Station's attributes as the catalogue lists them, the process time set on the instance.
fn station() -> Vec<AttributeView> {
    vec![
        view("process_time", Some(json!("00:01:00")), ValueFrom::Instance),
        view("failures", None, ValueFrom::NotSet),
        view("starting_mus", None, ValueFrom::NotSet),
        view("capacity", Some(json!(1)), ValueFrom::BuiltIn),
        view("start", None, ValueFrom::NotSet),
        view("load_time", None, ValueFrom::NotSet),
        view("unload_time", None, ValueFrom::NotSet),
        view("dimensions", None, ValueFrom::NotSet),
        view("description", None, ValueFrom::NotSet),
        view("state_notes", None, ValueFrom::NotSet),
        view("distribution", Some(json!("round_robin")), ValueFrom::BuiltIn),
        view("detour", None, ValueFrom::NotSet),
        view("on_entry", None, ValueFrom::NotSet),
        view("on_exit", None, ValueFrom::NotSet),
    ]
}

#[test]
fn a_stations_attributes_fall_into_groups_by_what_they_are_about() {
    let attributes = station();
    let groups: Vec<(Group, Vec<&str>)> =
        grouped(&attributes, "Station").into_iter().map(|(group, views)| (group, views.iter().map(|view| view.attribute.as_str()).collect())).collect();
    assert_eq!(
        groups,
        [
            (Group::Work, vec!["process_time", "starting_mus", "capacity", "start", "load_time", "unload_time"]),
            (Group::Routing, vec!["distribution", "detour"]),
            (Group::Failures, vec!["failures"]),
            (Group::Code, vec!["on_entry", "on_exit"]),
            (Group::Size, vec!["dimensions"]),
            (Group::Notes, vec!["description", "state_notes"]),
            (Group::Own, vec![]),
        ]
    );
    assert_eq!(Group::Work.title("Station"), "Process");
    assert_eq!(Group::Work.title("Source"), "Creating MUs");
}

#[test]
fn every_attribute_a_model_file_knows_has_a_group_and_a_new_hook_goes_to_code() {
    for built_in in crabsim_model::BUILT_IN_CLASSES {
        for attribute in crabsim_model::Attribute::ALL.iter().filter(|attribute| attribute.applies_to(built_in)) {
            assert_ne!(group_of(attribute.name(), built_in), Group::Other, "{built_in}'s {}", attribute.name());
        }
    }
    assert_eq!(group_of("on_change", "Station"), Group::Code, "observer hooks land with the other hooks");
    assert_eq!(group_of("tool_wear", "Station"), Group::Own, "one crabsim doesn't have is the user's own");
}

#[test]
fn attributes_of_ones_own_come_last_and_their_header_says_each_by_its_name() {
    let mut attributes = station();
    attributes.push(view("tool_wear", Some(json!("40%")), ValueFrom::Instance));
    attributes.push(view("operator", Some(json!("")), ValueFrom::Class("Press".into())));
    let groups = grouped(&attributes, "Station");
    let (group, views) = groups.last().unwrap();
    assert_eq!((*group, summary(views).as_str()), (Group::Own, "tool_wear 40%, operator none"));
    // A class's rows, without the name of the attribute they are written in.
    let declared = view("own_attributes", Some(json!({ "tool_wear": { "type": "Share", "default": "0%" }, "order": { "type": "Int" } })), ValueFrom::Instance);
    assert_eq!(summary(&[&declared]), "tool_wear Share 0%, order Int");
    assert_eq!(summary(&[]), "none");
}

#[test]
fn an_assembly_stations_start_is_about_its_parts_and_a_disassembly_stations_unload_has_its_own_group() {
    assert_eq!(group_of("start", "AssemblyStation"), Group::Parts);
    assert_eq!(group_of("start", "Station"), Group::Work);
    assert_eq!(group_of("unload", "DisassemblyStation"), Group::TakingOff);
    assert_eq!(group_of("places", "IndexingTable"), Group::Places);
}

#[test]
fn a_folded_header_says_what_is_set_in_it_and_whether_the_instance_sets_its_own() {
    let attributes = station();
    let groups = grouped(&attributes, "Station");
    let (_, work) = &groups[0];
    assert_eq!(summary(work), "process_time 00:01:00, capacity 1");
    assert!(set_here(work));
    let (_, failures) = &groups[2];
    assert_eq!(summary(failures), "not set");
    assert!(!set_here(failures));
    let long: Vec<AttributeView> = (0..6).map(|n| view("description", Some(json!(format!("a long description, number {n}"))), ValueFrom::Instance)).collect();
    let long: Vec<&AttributeView> = long.iter().collect();
    let line = summary(&long);
    assert!(line.chars().count() <= SUMMARY_LENGTH && line.ends_with('\u{2026}'), "{line}");
}

#[test]
fn every_group_is_folded_when_a_window_opens_and_a_click_opens_it() {
    let mut folds = Folds::default();
    assert!(Group::ALL.iter().all(|&group| !folds.is_open(group)));
    folds.toggle(Group::Failures);
    assert!(folds.is_open(Group::Failures));
    folds.toggle(Group::Failures);
    assert!(!folds.is_open(Group::Failures));
}

#[test]
fn stepping_folds_the_open_group_and_opens_the_next_its_header_taking_the_keyboard() {
    let present = [Group::Work, Group::Routing, Group::Failures];
    let mut folds = Folds::default();
    assert_eq!(folds.step(&present, false), Some(Group::Work), "the first, when none is open");
    assert!(folds.take_focus(Group::Work) && !folds.take_focus(Group::Work), "once");
    assert_eq!(folds.step(&present, false), Some(Group::Routing));
    assert!(!folds.is_open(Group::Work) && folds.is_open(Group::Routing));
    assert_eq!(folds.step(&present, true), Some(Group::Work), "back");
    folds.step(&present, false);
    folds.step(&present, false);
    assert_eq!(folds.step(&present, false), None, "past the last everything is folded");
    assert!(present.iter().all(|&group| !folds.is_open(group)));
    assert!(folds.take_focus(Group::Failures), "the keyboard stays on the last header");
    assert_eq!(folds.step(&present, false), Some(Group::Work), "and begins again");
}

#[test]
fn stepping_moves_on_from_the_group_opened_last_by_a_click() {
    let present = [Group::Work, Group::Routing, Group::Failures];
    let mut folds = Folds::default();
    folds.toggle(Group::Work);
    folds.toggle(Group::Routing);
    assert_eq!(folds.step(&present, false), Some(Group::Failures));
    assert!(folds.is_open(Group::Work), "only the group stepped from folds");
}

#[test]
fn an_assembly_and_disassembly_stations_entries_are_summed_up_in_words() {
    use crabsim_window::groups::value_words;
    assert_eq!(value_words("main", &json!({"class": "Pallet"})), "Pallet");
    assert_eq!(value_words("parts", &json!([{"entrance": 2, "count": 2}, {"class": "Trim set"}])), "2 by entrance 2, 1 Trim set");
    assert_eq!(value_words("unload", &json!([{"class": "Part", "exit": 1}])), "all Part to exit 1");
    assert_eq!(value_words("unload", &json!([{"where": {"attribute": "colour", "equals": "blue"}, "count": 1, "exit": 2}])), "1 where colour is blue to exit 2");
    assert_eq!(value_words("capacity", &json!(1)), "1");
}
