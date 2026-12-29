//! What the window says about states: the help for an object's type with the model's own notes,
//! one colour per state, and the name and state shown on hovering an object. No window.

mod common;

use common::{Watched, STATION_1};
use crabsim::ObjectKind;
use crabsim_model::State;
use crabsim_window::help::states;
use crabsim_window::view::{rgb, Shade};
use serde_json::json;

#[test]
fn the_help_lists_the_states_an_objects_type_can_be_in_each_with_what_it_means() {
    let station: Vec<&str> = states("Station", None).iter().map(|help| help.state.label()).collect();
    assert_eq!(station, ["Busy", "Loading", "Unloading", "Blocked", "Idle", "Receiving", "Failed", "Stopped", "Paused"]);
    let source: Vec<State> = states("Source", None).iter().map(|help| help.state).collect();
    assert_eq!(source, [State::Busy, State::Blocked, State::Failed, State::Stopped, State::Paused], "every object can be interrupted");
    let drain: Vec<State> = states("Drain", None).iter().map(|help| help.state).collect();
    assert_eq!(drain, [State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused]);
    let buffer: Vec<&str> = states("Buffer", None).iter().map(|help| help.state.label()).collect();
    assert_eq!(buffer, ["Holding", "Blocked", "Idle", "Receiving", "Failed", "Stopped", "Paused"], "a Buffer does no work, so it is holding rather than busy");
    let conveyor: Vec<&str> = states("Conveyor", None).iter().map(|help| help.state.label()).collect();
    assert_eq!(conveyor, ["Busy", "Blocked", "Idle", "Failed", "Stopped", "Paused"], "a conveyor receives nothing: it takes an MU at once");
    for built_in in crabsim_model::BUILT_IN_OBJECT_CLASSES {
        assert!(states(built_in, None).iter().all(|help| !help.meaning.is_empty() && help.note.is_none()), "{built_in}");
    }
    let busy = |built_in| states(built_in, None)[0].meaning;
    assert_ne!(busy("Source"), busy("Station"), "what Busy means depends on the type");
}

#[test]
fn the_models_own_notes_sit_beside_crabsims_meaning_never_instead_of_it() {
    let notes = json!({ "blocked": "waits for the conveyor to clear" });
    let help = states("Station", Some(&notes));
    let blocked = help.iter().find(|help| help.state == State::Blocked).unwrap();
    assert_eq!(blocked.note.as_deref(), Some("waits for the conveyor to clear"));
    assert_eq!(blocked.meaning, states("Station", None).iter().find(|help| help.state == State::Blocked).unwrap().meaning);
    assert!(help.iter().filter(|help| help.state != State::Blocked).all(|help| help.note.is_none()));
}

#[test]
fn every_state_has_its_own_colour_and_stopped_is_a_darker_red_than_failed() {
    let shades = [Shade::Unknown, Shade::Idle, Shade::Busy, Shade::Holding, Shade::Blocked, Shade::Paused, Shade::Failed, Shade::Stopped];
    for (i, a) in shades.iter().enumerate() {
        for b in &shades[i + 1..] {
            assert_ne!(rgb(*a), rgb(*b), "{a:?} and {b:?}");
        }
    }
    let [failed_r, failed_g, failed_b] = rgb(Shade::Failed);
    let [stopped_r, stopped_g, stopped_b] = rgb(Shade::Stopped);
    assert!(stopped_r < failed_r && stopped_r > 2.0 * stopped_g && stopped_r > 2.0 * stopped_b, "dark red");
    assert!(failed_r > 2.0 * failed_g && failed_r > 2.0 * failed_b, "red");
    for state in State::ALL {
        assert_ne!(Shade::of(state), Shade::Unknown);
    }
}

#[test]
fn hovering_an_object_names_it_and_its_state() {
    let mut watched = Watched::demo();
    watched.frame();
    assert_eq!(watched.view.hover_text(STATION_1), "Station 1: no state yet, before Init");
    watched.session.start().unwrap();
    watched.at(12);
    assert_eq!(watched.view.hover_text(STATION_1), "Station 1: Busy");
    watched.session.stop_object(STATION_1).unwrap();
    watched.frame();
    assert_eq!(watched.view.hover_text(STATION_1), "Station 1: Stopped");
}

#[test]
fn every_kind_of_object_is_explained_in_one_or_two_sentences() {
    for built_in in crabsim_model::BUILT_IN_OBJECT_CLASSES {
        let about = crabsim_window::help::about(built_in);
        let sentences = about.matches(". ").count() + usize::from(about.ends_with('.'));
        assert!((1..=2).contains(&sentences), "{built_in}: {about}");
        let words = crabsim_window::help::in_words(built_in);
        assert!(about.starts_with(&format!("A {words}")) || about.starts_with(&format!("An {words}")), "{built_in} names itself first: {about}");
    }
}

#[test]
fn an_assembly_or_disassembly_station_is_not_explained_as_a_station() {
    // The engine reports both as Stations (issue: a Disassembly station's window said "Station").
    let assembly: Vec<State> = states("AssemblyStation", None).iter().map(|help| help.state).collect();
    assert!(assembly.contains(&State::WaitingForParts), "{assembly:?}");
    assert!(!states("Station", None).iter().any(|help| help.state == State::WaitingForParts));
    assert_ne!(crabsim_window::help::about("DisassemblyStation"), crabsim_window::help::about("Station"));
    assert_ne!(crabsim_window::help::about("IndexingTable"), crabsim_window::help::about("Station"));
    assert_eq!(crabsim_window::help::kind_of("DisassemblyStation"), Some(ObjectKind::Station));
}

#[test]
fn a_window_says_which_class_an_object_is_and_what_its_built_on() {
    use crabsim_window::help::what_it_is;
    assert_eq!(what_it_is("Trim unload station", Some("DisassemblyStation")), "Trim unload station, Disassembly station");
    assert_eq!(what_it_is("Seat marriage", Some("AssemblyStation")), "Seat marriage, Assembly station");
    assert_eq!(what_it_is("Turntable", Some("IndexingTable")), "Turntable, Indexing table");
    assert_eq!(what_it_is("DisassemblyStation", Some("DisassemblyStation")), "Disassembly station");
    assert_eq!(what_it_is("Station", Some("Station")), "Station");
    assert_eq!(what_it_is("Broken", None), "Broken", "a class whose chain isn't sound is named as it is");
}
