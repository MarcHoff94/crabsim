//! What is expected of an object or a class, in its window (spec issue 408, V4), without a window.

use crabsim::figures::Figure;
use crabsim::ObjectKind;
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::Model;
use crabsim_window::at_object::{lines, rows, About, Checked, Checks, Chosen, InWhich, Line, Row, Saving, Setting, Values, What};
use crabsim_window::expecting::Said;
use crabsim_window::status::{Status, Tone};
use serde_json::{json, Value};
use std::path::PathBuf;

/// A door line whose Hang door is one of two Line stations.
fn model() -> Model {
    crabsim_model::load(&file().to_string()).unwrap()
}

fn file() -> Value {
    json!({ "format_version": 5,
        "classes": [{ "name": "Line station", "parent": "Station" }],
        "instances": [
            { "name": "Doors in", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "50" } },
            { "name": "Fit hinges", "class": "Line station", "position": { "x": 4, "y": 0 }, "attributes": { "process_time": "42" } },
            { "name": "Hang door", "class": "Line station", "position": { "x": 8, "y": 0 }, "attributes": { "process_time": "48" } },
            { "name": "Finished doors", "class": "Drain", "position": { "x": 12, "y": 0 } }],
        "connections": [
            { "from": "Doors in", "to": "Fit hinges", "exit": 1, "entrance": 1 }, { "from": "Fit hinges", "to": "Hang door", "exit": 1, "entrance": 1 },
            { "from": "Hang door", "to": "Finished doors", "exit": 1, "entrance": 1 }],
        "scenarios": [{ "name": "Normal day", "length": "1d" }, { "name": "Half a day", "length": "12h" }],
        "expectations": [
            { "id": "busy", "text": "Hang door.working_share since start >= 80%", "scenarios": ["Normal day"] },
            { "id": "each", "text": "every Line station.working_share since start >= 90%", "scenarios": ["Normal day", "Half a day"] },
            { "id": "mean", "text": "mean Station.blocked_share since start <= 5%", "scenarios": ["Normal day"] },
            { "id": "holds", "text": "Hang door.mus always <= 1", "scenarios": ["Normal day"] },
            { "id": "class", "text": "Hang door.entering_mu.class = MU", "scenarios": ["Normal day"] },
            { "id": "rate", "text": "Finished doors.throughput_per_hour since start >= 60/h", "scenarios": ["Normal day"] }] })
}

/// The model checked in both scenarios, and what the catalogue says of it.
fn checked(name: &str) -> (Catalogue, PathBuf, Status) {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-at-object-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let catalogue = Catalogue::open(for_tests::settings(&folder, Source::Ui)).unwrap();
    catalogue.call("write_model", json!({ "path": "line.json", "text": file().to_string() })).unwrap();
    catalogue.call("run_scenarios", json!({ "path": "line.json" })).unwrap();
    for _ in 0..100 {
        let status = Status::from_json(&catalogue.call("get_status", json!({ "path": "line.json", "full": true })).unwrap());
        if !status.checking() && status.scenarios.iter().all(|scenario| scenario.run.is_some()) {
            return (catalogue, folder, status);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the check never ended");
}

fn read(catalogue: &Catalogue, status: &Status, scenario: &str, about: &About) -> Checked {
    let run = status.scenarios.iter().find(|block| block.name == scenario).and_then(|block| block.run.clone()).unwrap();
    Checked::read(&catalogue.call("run_results", Checked::question(&run, about)).unwrap())
}

fn row(rows: &[Row], figure: Figure) -> Vec<&Row> {
    rows.iter().filter(|row| row.what == What::Figure(figure)).collect()
}

fn line(row: &Row) -> &Line {
    row.line.as_ref().expect("an expectation on it")
}

#[test]
fn an_object_shows_its_last_check_with_what_is_expected_of_it_and_of_its_class() {
    let (catalogue, folder, status) = checked("object");
    let (model, about) = (model(), About::Object("Hang door".into()));
    let found = read(&catalogue, &status, "Normal day", &about);
    let expected = lines(&about, "Normal day", &status, &model, Some(&found));
    assert_eq!(expected.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["busy", "each", "mean", "holds", "class"], "not the Drain's");
    let rows = rows(Some(ObjectKind::Station), Values::Check(Some(&found)), &expected);

    // Hang door takes 48 s for a door that comes every 50 s.
    let [its_own, of_class] = row(&rows, Figure::WorkingShare)[..] else { panic!("one row for each expectation") };
    assert!(its_own.value.starts_with("95.9"), "{}", its_own.value);
    assert_eq!((line(its_own).whom.as_str(), line(its_own).verdict.0.as_str(), &line(its_own).class), ("Hang door only", "met", &None));
    assert!(of_class.goes_on && of_class.value.is_empty(), "the figure and its value stand once");
    assert_eq!((line(of_class).whom.as_str(), line(of_class).class.as_deref()), ("every Line station", Some("Line station")));
    // The class as a whole misses it, for Fit hinges is busy 84% of the time, but Hang door meets it.
    assert_eq!(status.expectations.iter().find(|line| line.id == "each").unwrap().inside("Normal day").unwrap().verdict.as_deref(), Some("not_met"));
    assert_eq!(line(of_class).verdict, ("met".to_string(), Tone::Met), "its own verdict");

    assert_eq!(line(row(&rows, Figure::BlockedShare)[0]).whom, "mean Station", "a class it is derived from");
    assert!(row(&rows, Figure::IdleShare)[0].line.is_none());
    // One on a figure the section doesn't show adds its row, and one without fields is text.
    assert_eq!((row(&rows, Figure::Mus)[0].value.as_str(), line(row(&rows, Figure::Mus)[0]).id.as_str()), ("1", "holds"));
    assert_eq!(rows.last().unwrap().what, What::Text("Hang door.entering_mu.class = MU".into()));

    // Another limit since is unchecked: the verdict was on the one before.
    let mut changed = status.clone();
    changed.expectations.iter_mut().find(|line| line.id == "busy").unwrap().text = "Hang door.working_share since start >= 99%".into();
    let busy = lines(&about, "Normal day", &changed, &model, Some(&found)).remove(0);
    assert_eq!((busy.verdict.0.as_str(), busy.found), ("unchecked", None));

    // In the other scenario only what counts there.
    let other = lines(&about, "Half a day", &status, &model, None);
    assert_eq!(other.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["each"]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_class_shows_how_many_of_its_objects_meet_each_and_the_mean_of_the_rest() {
    let (catalogue, folder, status) = checked("class");
    let (model, about) = (model(), About::Class("Line station".into()));
    let found = read(&catalogue, &status, "Normal day", &about);
    assert_eq!(found.objects, 2);
    let expected = lines(&about, "Normal day", &status, &model, Some(&found));
    let rows = rows(Some(ObjectKind::Station), Values::ClassCheck(Some(&found)), &expected);
    let each = row(&rows, Figure::WorkingShare)[0];
    assert_eq!((each.value.as_str(), line(each).verdict.0.as_str()), ("1 of 2 met", "not met"));
    assert_eq!(line(each).class, None, "changed here");
    assert_eq!(line(row(&rows, Figure::BlockedShare)[0]).class.as_deref(), Some("Station"), "changed in that class's window");
    // (0.04 + 0.16) / 2, about.
    let idle: f64 = row(&rows, Figure::IdleShare)[0].value.trim_end_matches(" %").parse().unwrap();
    assert!((9.0..11.0).contains(&idle), "{idle}");
    assert_eq!(about.subjects(&model).iter().map(|(subject, _)| subject.as_str()).collect::<Vec<_>>(), ["every Line station", "mean Line station"]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_run_on_the_canvas_shows_its_own_values_beside_the_expectations() {
    let status = Status::from_json(&json!({ "scenarios": [{ "name": "Normal day" }], "expectations": [
        { "id": "busy", "text": "Hang door.working_share since start >= 80%", "scenarios": [{ "scenario": "Normal day", "verdict": "met", "current": true, "found": "96%" }] },
        { "id": "holds", "text": "Hang door.mus always <= 1", "scenarios": [{ "scenario": "Normal day" }] }] }));
    let expected = lines(&About::Object("Hang door".into()), "Normal day", &status, &model(), None);
    let live = |what: &What| (*what == What::Figure(Figure::Mus)).then(|| "0".to_string());
    let of_the_run = vec![(What::Figure(Figure::WorkingShare), "12.5 %".to_string()), (What::Pauses, "2".to_string())];
    let rows = rows(Some(ObjectKind::Station), Values::Live(of_the_run, &live), &expected);
    assert_eq!(rows.iter().map(|row| row.value.as_str()).collect::<Vec<_>>(), ["12.5 %", "2", "0"]);
    assert_eq!(line(&rows[2]).verdict.0, "unchecked");
}

#[test]
fn without_a_check_the_figures_stand_open_for_an_expectation() {
    for kind in [ObjectKind::Source, ObjectKind::Station, ObjectKind::Buffer, ObjectKind::Conveyor, ObjectKind::CrossConveyor, ObjectKind::Drain] {
        let rows = rows(Some(kind), Values::Check(None), &[]);
        assert!(rows.len() >= 2 && rows.iter().all(|row| row.value == "\u{2013}"), "{kind:?}: {rows:?}");
    }
}

/// The scenario chosen in a window is remembered for each model, and asked for rather than picked.
#[test]
fn the_scenario_is_asked_for_and_remembered_for_each_model() {
    let file = std::env::temp_dir().join(format!("crabsim-ui-chosen-{}.json", std::process::id()));
    std::fs::write(&file, r#"{ "verdicts": false }"#).unwrap();
    let both = ["Normal day", "Half a day"];
    let mut chosen = Chosen::read(&file);
    assert_eq!(chosen.shown("a.json", &both, None), InWhich::Unsaid);
    assert_eq!(chosen.shown("a.json", &both[..1], None), InWhich::Only("Normal day".into()));
    assert_eq!(chosen.shown("a.json", &[], None), InWhich::None);
    chosen.choose("a.json", "Half a day");
    chosen.write(&file).unwrap();
    let again = Chosen::read(&file);
    assert_eq!(again.shown("a.json", &both, None), InWhich::Chosen("Half a day".into()));
    assert_eq!(again.shown("b.json", &both, None), InWhich::Unsaid);
    assert_eq!(again.shown("a.json", &both, Some("Normal day")), InWhich::Played("Normal day".into()), "the one played");
    assert_eq!(again.shown("a.json", &["Normal day", "Bad day"], None), InWhich::Unsaid, "one removed since is asked for again");
    let whole: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(whole["verdicts"], false, "the rest of the file stays");
    let _ = std::fs::remove_file(&file);
}

#[test]
fn an_expectation_begun_at_a_figure_counts_in_the_scenario_shown_and_can_be_for_the_class() {
    let model = model();
    let about = About::Object("Hang door".into());
    let mut setting = Setting::new(&about, Some(Figure::Availability), "Half a day", &model);
    assert_eq!(setting.edit.scenarios, ["Half a day"]);
    let subjects = about.subjects(&model);
    assert_eq!(subjects.iter().map(|(_, said)| said.as_str()).collect::<Vec<_>>(), ["Hang door only", "every Line station", "every Station"]);
    let fields = setting.edit.fields.as_mut().unwrap();
    fields.value = "93".into();
    assert_eq!(fields.line(), Ok("Hang door.availability since start >= 93%".into()));
    fields.choose_subject(subjects[1].0.clone(), &model);
    let line = fields.line().unwrap();
    assert_eq!(line, "every Line station.availability since start >= 93%");
    assert!(model.read_line(&line).is_ok() && matches!(Said::of(&line), Said::Columns { .. }));
}

/// A run that ended never changes, so its figures are asked for once for each object.
#[test]
fn a_last_check_is_read_once_for_each_run_and_object() {
    let mut checks = Checks::default();
    let (door, seals) = (About::Object("Hang door".into()), About::Object("Fit seals".into()));
    assert!(checks.wants("run-1", &door) && !checks.wants("run-1", &door));
    assert!(checks.get("run-1", &door).is_none(), "on its way");
    checks.came("run-1".into(), door.clone(), Ok(Checked::default()));
    assert!(checks.get("run-1", &door).is_some() && !checks.wants("run-1", &door));
    assert!(checks.wants("run-1", &seals) && checks.wants("run-2", &door));
}

#[test]
fn the_fields_stay_until_the_status_has_what_was_saved() {
    let (_catalogue, folder, status) = checked("arrived");
    let about = About::Object("Hang door".into());
    let mut setting = Setting::of("busy", "Normal day", &status).unwrap();
    assert!(!setting.arrived(&status), "still being typed in");
    setting.saving = Saving::Saved(0);
    assert!(setting.arrived(&status), "it is there as it was saved");
    setting.edit.text = "Hang door.working_share since start >= 70%".into();
    setting.saving = Saving::Saved(0);
    assert!(!setting.arrived(&status), "a status that was on its way before");
    assert!(setting.arrived(&status), "the next one was read after");
    setting.removing = true;
    setting.saving = Saving::Saved(0);
    assert!(!setting.arrived(&status), "not removed yet");
    let mut added = Setting::new(&about, Some(Figure::MusIn), "Normal day", &model());
    added.edit.text = "Hang door.mus_in since start >= 5".into();
    added.saving = Saving::Saved(0);
    assert!(!added.arrived(&status));
    let _ = std::fs::remove_dir_all(&folder);
}
