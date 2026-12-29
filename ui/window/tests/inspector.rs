//! Selecting objects, the inspector, interventions and their marks, tested without a window.

mod common;

use common::{Watched, SOURCE, STATION_1, STATION_2};
use crabsim::{demo, FailureProfile, ModelDescription, ObjectKind, Position, SimTime, Dimensions};
use crabsim::random_numbers::Distribution;
use crabsim_window::view::{Intervention, Point, StepBack, ViewState};
use std::time::Duration;

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// The demo started and run to `secs`, then halted, with `id` selected.
fn halted_at(secs: u64, id: u32) -> Watched {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(secs);
    watched.session.halt().unwrap();
    watched.frame();
    watched.view.select(Some(id));
    watched
}

/// Sends an intervention as the window does: to the session, and noted in the view.
fn intervene(watched: &mut Watched, id: u32, intervention: Intervention) {
    match &intervention {
        Intervention::Pause => watched.session.pause(id),
        Intervention::Resume => watched.session.resume(id),
        Intervention::Stop => watched.session.stop_object(id),
        Intervention::EndStop => watched.session.end_stop(id),
        Intervention::SetProcessTime(time) => watched.session.set_process_time(id, *time),
        Intervention::SetOwn(own) => watched.session.set_object_value(id, own.id, own.to.clone()),
    }
    .unwrap();
    let wall = watched.wall();
    watched.view.intervened(id, intervention, wall);
    watched.frame();
}

// ---------- Selecting ----------

#[test]
fn a_click_inside_an_object_finds_it_and_one_beside_it_finds_nothing() {
    let view = ViewState::new(&demo::model());
    // Station 1 is 2 x 1.5 m at (4, 0).
    assert_eq!(view.object_at(point(4.9, 0.7)), Some(STATION_1));
    assert_eq!(view.object_at(point(4.0, 0.0)), Some(STATION_1));
    assert_eq!(view.object_at(point(5.1, 0.0)), None);
    assert_eq!(view.object_at(point(2.0, 0.0)), None, "between the Source and Station 1");
}

#[test]
fn a_click_finds_a_rotated_object_by_its_rotated_outline() {
    let mut model = ModelDescription::new();
    let no_failures = FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0);
    let station = model.add_station(secs(5), no_failures);
    model.set_position(station, Position { x: 0.0, y: 0.0, z: 0.0 });
    model.set_dimensions(station, Dimensions { length: 4.0, width: 1.0, height: 1.0, rotation_degrees: 90.0 });
    let view = ViewState::new(&model);
    assert_eq!(view.object_at(point(0.0, 1.8)), Some(station), "along its length, now upright");
    assert_eq!(view.object_at(point(1.8, 0.0)), None, "across it");
}

#[test]
fn selecting_nothing_inspects_nothing() {
    let mut view = ViewState::new(&demo::model());
    assert_eq!(view.selected(), None);
    assert!(view.inspection().is_none());
    view.select(Some(STATION_1));
    assert_eq!(view.selected(), Some(STATION_1));
    view.select(None);
    assert!(view.inspection().is_none());
}

// ---------- What the inspector says ----------

#[test]
fn the_inspector_names_the_object_and_says_what_it_is_doing() {
    let watched = halted_at(12, STATION_1);
    let inspection = watched.view.inspection().unwrap();
    assert_eq!(inspection.name, "Station 1");
    assert_eq!(inspection.kind, ObjectKind::Station);
    assert_eq!(inspection.state, "Busy");
    assert_eq!(inspection.contents.len(), 1);
    // Its first MU came at 5 s and takes 10 s.
    assert_eq!(inspection.remaining, Some(secs(3)));
    assert_eq!(inspection.blocked, None);
    assert!(inspection.interrupted_by.is_empty());
}

#[test]
fn a_blocked_object_names_the_mu_it_holds_and_what_each_successor_is_doing() {
    // The Source makes an MU every 5 s, and Station 1 takes 10 s, so from 10 s the Source waits.
    let mut watched = halted_at(12, SOURCE);
    let held = watched.view.picture().object(SOURCE).unwrap().contents()[0];
    let inspection = watched.view.inspection().unwrap();
    assert_eq!(inspection.state, "Blocked");
    assert_eq!(inspection.blocked.as_deref(), Some(format!("Holding MU {held}: Station 1 is busy").as_str()));

    intervene(&mut watched, STATION_1, Intervention::Stop);
    let inspection = watched.view.inspection().unwrap();
    assert_eq!(
        inspection.blocked.as_deref(),
        Some(format!("Holding MU {held}: Station 1 is stopped").as_str())
    );
}

#[test]
fn a_stopped_object_lists_every_interruption_and_since_when() {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(12);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    watched.at(14);
    intervene(&mut watched, STATION_1, Intervention::Stop);
    watched.at(15);
    watched.view.select(Some(STATION_1));
    let inspection = watched.view.inspection().unwrap();
    assert_eq!(inspection.state, "Interrupted");
    assert_eq!(inspection.interrupted_by, vec!["Stop since 00:00:14", "Pause since 00:00:12"]);
    // The work froze at 12 s, 3 s before its MU was done.
    assert_eq!(inspection.remaining, Some(secs(3)));
}

#[test]
fn details_come_from_a_full_state() {
    let mut watched = halted_at(12, STATION_1);
    let from_init = watched.view.inspection().unwrap().details.unwrap();
    assert_eq!(from_init.as_of, SimTime::ZERO, "the state from Init, until one is asked for");
    watched.details();
    let details = watched.view.inspection().unwrap().details.unwrap();
    assert_eq!(details.as_of, secs(12));
    assert_eq!(details.process_time, Some(secs(10)));
    assert_eq!(details.configured_process_time, Some(secs(10)));
    assert_eq!(details.waiting, vec!["Source"], "the Source waits for Station 1");
    assert_eq!(details.statistics.mus_in, 1);
    assert_eq!(details.statistics_since, SimTime::ZERO);
}

const DRAIN: u32 = 13;

/// The labels of an object's statistics rows, after a while, as the inspector shows them.
fn statistics_labels(watched: &mut Watched, id: u32) -> Vec<&'static str> {
    watched.view.select(Some(id));
    watched.details();
    watched.view.inspection().unwrap().statistics_rows().iter().map(|row| row.name()).collect()
}

#[test]
fn each_type_shows_only_the_statistics_that_can_vary_for_it() {
    let mut watched = halted_at(600, STATION_1);
    assert_eq!(statistics_labels(&mut watched, SOURCE), ["mus_out", "blocked_share"]);
    assert_eq!(
        statistics_labels(&mut watched, STATION_1),
        ["mus_in", "mus_out", "working_share", "blocked_share", "idle_share", "failed_share", "paused_share", "failures", "Pauses", "availability"]
    );
    assert_eq!(statistics_labels(&mut watched, DRAIN), ["throughput_per_hour", "mus_in", "mean_lead_time_s"]);
    let rows = watched.view.inspection().unwrap().statistics_rows();
    assert!(rows[0].value.ends_with(" an hour"), "{:?}", rows[0]);
}

#[test]
fn a_source_buffer_or_drain_shows_its_interruptions_once_it_has_had_some() {
    let mut watched = halted_at(600, STATION_1);
    intervene(&mut watched, SOURCE, Intervention::Pause);
    assert_eq!(statistics_labels(&mut watched, SOURCE), ["mus_out", "blocked_share", "failed_share", "paused_share", "failures", "Pauses", "availability"]);
    assert_eq!(watched.view.inspection().unwrap().state, "Interrupted");
}

#[test]
fn process_time_names_the_configured_one_only_when_it_differs() {
    let mut watched = halted_at(12, STATION_1);
    watched.details();
    let details = watched.view.inspection().unwrap().details.unwrap();
    assert_eq!(details.process_time_text().as_deref(), Some("00:00:10"));
    intervene(&mut watched, STATION_1, Intervention::SetProcessTime(secs(20)));
    watched.details();
    let details = watched.view.inspection().unwrap().details.unwrap();
    assert_eq!(details.process_time_text().as_deref(), Some("00:00:20 (configured 00:00:10)"));
    watched.view.select(Some(SOURCE));
    watched.details();
    assert_eq!(watched.view.inspection().unwrap().details.unwrap().process_time_text(), None, "a Source has none");
}

#[test]
fn the_changes_reset_would_keep_are_each_stations_last_process_time_that_differs() {
    let mut watched = halted_at(12, STATION_1);
    assert!(watched.view.changes().is_empty());
    intervene(&mut watched, STATION_1, Intervention::SetProcessTime(secs(20)));
    intervene(&mut watched, STATION_2, Intervention::SetProcessTime(secs(30)));
    intervene(&mut watched, STATION_1, Intervention::SetProcessTime(secs(25)));
    intervene(&mut watched, STATION_1, Intervention::Pause);
    let described: Vec<String> = watched.view.changes().iter().map(|change| change.describe()).collect();
    assert_eq!(described, ["Station 1's process_time, 00:00:25", "Station 2's process_time, 00:00:30"]);

    // Station 2 set back to what it was configured with is no change at all.
    let configured = {
        watched.view.select(Some(STATION_2));
        watched.details();
        watched.view.inspection().unwrap().details.unwrap().configured_process_time.unwrap()
    };
    intervene(&mut watched, STATION_2, Intervention::SetProcessTime(configured));
    let changed: Vec<u32> = watched.view.changes().iter().map(|change| change.object).collect();
    assert_eq!(changed, [STATION_1]);
    let change = &watched.view.changes()[0];
    assert_eq!((change.name.as_str(), change.attribute.as_str(), &change.value), ("Station 1", "process_time", &serde_json::json!("00:00:25")));
}

// ---------- Asking for full states ----------

#[test]
fn full_states_are_asked_for_only_while_something_is_selected() {
    let mut watched = halted_at(12, STATION_1);
    watched.view.select(None);
    assert!(!watched.view.wants_state(watched.wall()));
    watched.view.select(Some(STATION_1));
    assert!(watched.view.wants_state(watched.wall()));
}

#[test]
fn full_states_are_asked_for_while_anything_is_watched_and_shared_between_watchers() {
    let mut watched = halted_at(12, STATION_1);
    watched.view.select(None);
    assert!(!watched.view.wants_state(watched.wall()), "nothing selected and nothing watched");
    watched.view.watch(&[STATION_2]);
    assert!(watched.view.wants_state(watched.wall()), "a window on an object that isn't selected");
    watched.view.watch(&[STATION_2, SOURCE]);
    watched.view.select(Some(STATION_1));
    watched.details();
    let later = watched.wall() + Duration::from_secs(10);
    assert!(!watched.view.wants_state(later), "one state serves the selection and both windows");
    watched.view.watch(&[]);
    watched.view.select(None);
    assert!(!watched.view.wants_state(watched.wall() + Duration::from_secs(20)), "nobody watching again");
}

#[test]
fn inspection_of_gives_each_object_its_own_and_none_for_an_unknown_id() {
    let mut watched = halted_at(12, STATION_1);
    watched.view.watch(&[STATION_2, SOURCE]);
    watched.details();
    let first = watched.view.inspection_of(STATION_1).unwrap();
    let second = watched.view.inspection_of(STATION_2).unwrap();
    let source = watched.view.inspection_of(SOURCE).unwrap();
    assert_eq!((first.name.as_str(), second.name.as_str(), source.name.as_str()), ("Station 1", "Station 2", "Source"));
    assert_eq!(source.kind, ObjectKind::Source);
    assert_eq!(first.state, "Busy");
    assert_eq!(second.state, "Idle", "an unselected object has its own state");
    assert!(first.details.is_some() && second.details.is_some() && source.details.is_some(), "one full state serves all three");
    assert_eq!(watched.view.inspection().unwrap().id, STATION_1, "the selection's is the same");
    assert!(watched.view.inspection_of(999).is_none());
}

#[test]
fn while_halted_a_state_is_asked_for_once_and_again_only_after_a_change() {
    let mut watched = halted_at(12, STATION_1);
    watched.details();
    let later = watched.wall() + Duration::from_secs(10);
    assert!(!watched.view.wants_state(later), "nothing has changed, so nothing is drawn");
    intervene(&mut watched, STATION_1, Intervention::SetProcessTime(secs(20)));
    assert!(watched.view.wants_state(watched.wall() + Duration::from_secs(1)));
    watched.details();
    let details = watched.view.inspection().unwrap().details.unwrap();
    assert_eq!(details.process_time, Some(secs(20)));
    assert_eq!(details.configured_process_time, Some(secs(10)));
}

#[test]
fn while_advancing_a_state_is_asked_for_twice_a_second() {
    let mut watched = Watched::demo();
    watched.view.select(Some(STATION_1));
    watched.session.start().unwrap();
    watched.at(1);
    watched.details();
    let asked = watched.wall();
    watched.at(2);
    assert!(watched.view.wants_state(asked + Duration::from_millis(500)));
    assert!(!watched.view.wants_state(asked + Duration::from_millis(300)));
}

#[test]
fn a_state_asked_for_doesnt_restart_measuring_the_speed_reached() {
    let mut watched = Watched::demo();
    watched.view.select(Some(STATION_1));
    watched.view.set_speed(120.0);
    watched.session.start().unwrap();
    watched.frame();
    for second in 1..=4 {
        watched.at(second);
        watched.details();
    }
    // The session runs at its own speed, 1, while the view asked for 120, so it reads as behind.
    assert_eq!(watched.view.achieved_speed(), Some(1.0));
}

// ---------- Interventions ----------

#[test]
fn interventions_are_offered_on_every_object_once_initialised() {
    let mut watched = Watched::demo();
    watched.view.select(Some(STATION_1));
    assert!(watched.view.inspection().unwrap().interventions.is_none(), "Init first");
    watched.session.step_forward().unwrap();
    watched.frame();
    let offered = watched.view.inspection().unwrap().interventions.unwrap();
    assert!(!offered.paused && !offered.stopped);
    watched.view.select(Some(SOURCE));
    assert!(watched.view.inspection().unwrap().interventions.is_some(), "a Source can be paused and stopped too");
}

#[test]
fn the_inspector_shows_which_interventions_are_on() {
    let mut watched = halted_at(12, STATION_2);
    intervene(&mut watched, STATION_2, Intervention::Pause);
    let offered = watched.view.inspection().unwrap().interventions.unwrap();
    assert!(offered.paused && !offered.stopped);
}

#[test]
fn each_intervention_leaves_a_mark_at_the_time_it_took_effect() {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(12);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    watched.at(20);
    intervene(&mut watched, STATION_1, Intervention::Resume);
    watched.at(30);
    let marks: Vec<(SimTime, String)> =
        watched.view.marks().iter().map(|mark| (mark.at, watched.view.describe(mark))).collect();
    assert_eq!(
        marks,
        vec![(secs(12), "Pause on Station 1".to_string()), (secs(20), "Resume on Station 1".to_string())]
    );
}

#[test]
fn going_back_counts_the_marks_it_would_drop_and_drops_them() {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(12);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    watched.at(20);
    intervene(&mut watched, STATION_1, Intervention::Resume);
    watched.at(30);
    assert_eq!(watched.view.lost_going_back(secs(30)), 0);
    assert_eq!(watched.view.lost_going_back(secs(20)), 0, "what happened at the time gone back to stays");
    assert_eq!(watched.view.lost_going_back(secs(15)), 1);
    assert_eq!(watched.view.lost_going_back(secs(10)), 2);
    watched.session.go_back(secs(15)).unwrap();
    watched.frame();
    assert_eq!(watched.view.marks().len(), 1);
    watched.session.reset().unwrap();
    watched.frame();
    assert!(watched.view.marks().is_empty(), "Reset drops every intervention");
}

/// Presses Step back as the window does, asking the session where it goes when the view doesn't
/// know. Returns what the view decided, `Now` or `Confirm`, and whether it had to ask.
fn press_step_back(watched: &mut Watched) -> (StepBack, bool) {
    match watched.view.step_back() {
        StepBack::Locate => {
            watched.session.halt().unwrap();
            watched.session.locate_step_back().unwrap();
            let wall = watched.wall();
            watched.view.commanded(wall);
            watched.view.locating_step_back();
            watched.frame();
            (watched.view.located_step_back().expect("the session answered"), true)
        }
        decided => (decided, false),
    }
}

/// Carries out what the view decided, confirming if it asked.
fn step_back_as_decided(watched: &mut Watched, decided: StepBack) {
    match decided {
        StepBack::Now => watched.session.step_back().unwrap(),
        StepBack::Confirm(to) => watched.session.go_back(to).unwrap(),
        StepBack::Locate => panic!("decided only once located"),
    }
    watched.frame();
}

#[test]
fn stepping_back_asks_only_on_the_step_that_drops_an_intervention() {
    // The Pause at 12 s makes it an instant, and the one before it is the Source's at 10 s.
    let mut watched = halted_at(12, STATION_1);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    for _ in 0..3 {
        watched.session.step_forward().unwrap();
        watched.frame();
    }
    let mut decisions = Vec::new();
    while !watched.view.marks().is_empty() {
        let from = watched.view.shown_time();
        let (decided, asked_session) = press_step_back(&mut watched);
        decisions.push((from, decided, asked_session));
        step_back_as_decided(&mut watched, decided);
    }
    assert_eq!(
        decisions,
        vec![
            ("00:02:24".to_string(), StepBack::Now, false),
            // After a step back the view hasn't seen the instant before, so it asks the session.
            ("00:02:01".to_string(), StepBack::Now, true),
            ("00:01:19".to_string(), StepBack::Now, true),
            ("00:00:12".to_string(), StepBack::Confirm(secs(10)), true),
        ]
    );
    assert_eq!(watched.view.shown_time(), "00:00:10");
}

#[test]
fn without_interventions_stepping_back_never_asks() {
    let mut watched = halted_at(30, STATION_1);
    for _ in 0..3 {
        assert_eq!(watched.view.step_back(), StepBack::Now);
        watched.session.step_back().unwrap();
        watched.frame();
    }
}

#[test]
fn while_advancing_with_interventions_stepping_back_finds_out_where_it_goes() {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(12);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    // With Station 1 paused, the next instants are at 2:10 and 3:13.
    watched.at(200);
    assert_eq!(watched.view.step_back(), StepBack::Locate);
    let (decided, _) = press_step_back(&mut watched);
    assert_eq!(decided, StepBack::Now, "the instant before the one on screen is after the Pause");
}

#[test]
fn another_command_while_finding_out_where_stepping_back_goes_cancels_it() {
    let mut watched = halted_at(12, STATION_1);
    intervene(&mut watched, STATION_1, Intervention::Pause);
    watched.session.step_back().unwrap();
    watched.frame();
    intervene(&mut watched, STATION_1, Intervention::Pause);
    assert_eq!(watched.view.step_back(), StepBack::Locate);
    watched.session.locate_step_back().unwrap();
    let wall = watched.wall();
    watched.view.commanded(wall);
    watched.view.locating_step_back();
    // Two steps forward let the view see where stepping back would go, but the user has moved on.
    for _ in 0..2 {
        watched.session.step_forward().unwrap();
        watched.view.commanded(wall);
    }
    watched.frame();
    assert_eq!(watched.view.located_step_back(), None, "stepping forward means the step back is off");
}

#[test]
fn an_intervention_where_nothing_else_happened_moves_where_stepping_back_goes() {
    // At 11 s, between the instants at 10 s and 15 s, the instant on screen is 10 s and stepping
    // back goes to the one before it, 5 s. A process time change records nothing, so it leaves
    // that alone. A Pause at 11 s makes 11 s an instant, so stepping back then goes to 10 s, and
    // the session's earlier answer no longer holds.
    let mut watched = halted_at(30, STATION_1);
    watched.session.go_back(secs(11)).unwrap();
    watched.frame();
    intervene(&mut watched, STATION_2, Intervention::SetProcessTime(secs(20)));
    assert_eq!(press_step_back(&mut watched), (StepBack::Confirm(secs(5)), true));
    intervene(&mut watched, STATION_1, Intervention::Pause);
    assert_eq!(press_step_back(&mut watched), (StepBack::Confirm(secs(10)), true));
}

