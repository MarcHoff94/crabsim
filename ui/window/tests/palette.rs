//! The command palette (spec issue 297, PR 6): its entries for objects, classes, commands and
//! results, ranked by a loose match on their names, and what Enter does. No window.

mod common;

use common::Watched;
use crabsim_window::keys::{Command, PromptKind};
use crabsim_window::palette::{commands, entries, ranked, score, Action, Enter, Kind, Palette, Placed, SHOWN};

fn line() -> Vec<(u32, &'static str, &'static str)> {
    vec![(0, "Source", "Source"), (1, "Saw", "Station"), (2, "Mill", "Station"), (3, "Assembly", "Station"), (4, "Drain", "Drain")]
}

fn placed(objects: &[(u32, &'static str, &'static str)]) -> Vec<Placed<'static>> {
    objects.iter().map(|&(id, name, class)| Placed { id, name, class }).collect()
}

#[test]
fn a_loose_match_finds_letters_in_order_and_ranks_a_beginning_first() {
    assert!(score("mll", "Mill").is_some(), "the letters in order, with gaps");
    assert!(score("llm", "Mill").is_none(), "not out of order");
    assert!(score("MILL", "mill").is_some(), "case doesn't count");
    assert!(score("go time", "Go to a time").is_some(), "spaces typed don't count");
    assert!(score("st", "Station 1") > score("st", "Fast and slow"), "a beginning before letters inside");
    assert!(score("sh", "Start or halt the run") > score("sh", "Speech"), "starts of words count");
    assert!(score("ill", "Mill") > score("ill", "In line late"), "letters together count more");
}

#[test]
fn every_object_class_and_command_is_found_by_its_name() {
    let objects = placed(&line());
    let all = entries(&objects, &[("Station", "Station"), ("Welding/Fast station", "Fast station")], None);
    let first = |typed: &str| &all[ranked(&all, typed)[0]];

    let mill = first("mill");
    assert_eq!((mill.kind, &mill.action, mill.detail.as_str()), (Kind::Object, &Action::Select(2), "Station"));
    let class = first("fast st");
    assert_eq!((class.kind, &class.action), (Kind::Class, &Action::OpenClass("Welding/Fast station".to_string())));
    assert_eq!(class.detail, "Welding/Fast station", "its path beside its own name");
    let start = first("start");
    assert_eq!((start.kind, &start.action, start.key), (Kind::Command, &Action::Do(Command::StartOrHalt), Some("Space")));
    let open = first("open a model");
    assert_eq!(open.action, Action::Prompt(PromptKind::Open));
}

#[test]
fn a_command_shows_its_key_and_is_found_by_it() {
    let all = commands();
    assert!(all.iter().filter(|entry| !matches!(entry.action, Action::Line(_) | Action::Open(_))).all(|entry| entry.key.is_some()), "every command a key does has its key");
    let found = |typed: &str| all[ranked(&all, typed)[0]].title.clone();
    assert_eq!(found("gt"), "Go to a time", "a key typed finds its command first");
    assert_eq!(found("t5"), "What the model must do");
    assert_eq!(found("t6"), "Results", "the t keys as numbered again");
    assert_eq!(found("?"), "Keys");
    let add = &all[ranked(&all, "add")[0]];
    assert_eq!(add.title, "Add an object", "the key's command before the line it begins");
    assert!(all.iter().any(|entry| entry.title == ":connect" && entry.action == Action::Line("connect ".to_string())), "each command line's verb, begun");
}

#[test]
fn with_nothing_typed_the_palette_lists_the_first_entries_and_at_most_twelve() {
    let objects = placed(&line());
    let all = entries(&objects, &[("Station", "Station")], None);
    assert_eq!(ranked(&all, ""), (0..SHOWN).collect::<Vec<_>>());
    assert_eq!(all[0].kind, Kind::Command, "without a run, the commands first");
    assert!(ranked(&all, "a").len() <= SHOWN);
    assert!(ranked(&all, ":add Mill").is_empty(), "a command line matches nothing");
}

#[test]
fn results_come_first_the_bottleneck_and_each_drain_and_station_and_show_them_in_the_dock() {
    let mut watched = Watched::demo();
    watched.view.set_statistics_open(true);
    watched.session.start().unwrap();
    watched.at(4 * 3_600);
    watched.session.halt().unwrap();
    watched.frame();
    watched.details();
    let results = watched.view.results().unwrap();
    let objects: Vec<Placed> = watched.view.objects().iter().map(|object| Placed { id: object.id, name: &object.name, class: "" }).collect();
    let all = entries(&objects, &[], Some(&results));

    let likely = &results.bottleneck.as_ref().unwrap().instance;
    assert_eq!(all[0].title, format!("Bottleneck: {likely}"), "the bottleneck first");
    assert_eq!(all[0].kind, Kind::Result);
    let id = objects.iter().find(|placed| placed.name == likely.as_str()).unwrap().id;
    assert_eq!(all[0].action, Action::Results(id), "choosing it selects it and shows the Results");
    let drain = &all[ranked(&all, "throughput")[0]];
    assert_eq!((drain.title.as_str(), drain.kind), ("throughput_per_hour of Drain", Kind::Result));
    assert!(drain.detail.ends_with("an hour"), "{}", drain.detail);
    let busy = &all[ranked(&all, "working_share of station 1")[0]];
    assert!(busy.detail.ends_with('%'), "{}", busy.detail);
}

#[test]
fn enter_does_the_chosen_entry_or_runs_a_command_line_and_closes_the_palette() {
    let objects = placed(&line());
    let all = entries(&objects, &[], None);
    let mut palette = Palette::default();
    palette.toggle();
    assert!(palette.is_open());

    palette.text = "m".to_string();
    palette.typed();
    let listed = ranked(&all, &palette.text);
    palette.step(true, listed.len());
    let second = all[listed[1]].action.clone();
    assert_eq!(palette.enter(&all, &listed), Enter::Act(second), "Down chose the second");
    assert!(!palette.is_open());

    palette.toggle();
    palette.step(false, 3);
    assert_eq!(palette.chosen(3), 2, "Up from the first goes round to the last");

    palette.text = ":add Station".to_string();
    assert_eq!(palette.enter(&all, &ranked(&all, &palette.text)), Enter::Line("add Station".to_string()));
    assert!(!palette.is_open());

    palette.toggle();
    palette.text = "zzzzqq".to_string();
    assert_eq!(palette.enter(&all, &ranked(&all, &palette.text)), Enter::Nothing, "nothing found does nothing");
    assert!(palette.is_open(), "and stays open");
    palette.toggle();
    assert!(!palette.is_open(), "Ctrl K again closes it");
}

#[test]
fn the_click_that_opens_the_palette_is_told_from_one_outside_it() {
    let mut palette = Palette::default();
    palette.toggle();
    assert!(palette.just_opened(), "the frame it opened in");
    assert!(!palette.just_opened(), "and not after");
}
