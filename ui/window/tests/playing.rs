//! A scenario played on the canvas (ADR 0043, spec issue 386): the run's values and warm-up, what
//! object windows and Results say of it, and what becomes of it when the model changes. No window.

mod common;

use common::FakeClock;
use crabsim::{RunState, SessionOutput, SessionStatus, SimTime};
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::playing::{Beside, Live};
use crabsim_window::scenarios::ScenarioEdit;
use crabsim_window::status::Tone;
use crabsim_window::view::{Control, ViewState, DEFAULT_MEASURING_PERIOD};
use crabsim_window::workspace::Workspace;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A Source every 60 s, two Stations of a class with 97% availability, one with a process time of
/// its own, a Conveyor and a Drain.
const LINE: &str = r#"{"format_version":4,
  "classes":[{"name":"Machine","parent":"Station","attributes":{"process_time":"45","failures":[{"name":"Fault","availability":0.97,"repair_time":{"erlang":{"mean":"300","k":2}}}]}}],
  "instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"60"}},
  {"name":"M1","class":"Machine","position":{"x":3,"y":0}},
  {"name":"M2","class":"Machine","position":{"x":6,"y":0},"attributes":{"process_time":"50"}},
  {"name":"Belt","class":"Conveyor","position":{"x":10,"y":0},"attributes":{"dimensions":{"length":4,"width":1,"height":1},"speed":0.5}},
  {"name":"Out","class":"Drain","position":{"x":14,"y":0}}],
  "connections":[
  {"from":"In","to":"M1","exit":1,"entrance":1},{"from":"M1","to":"M2","exit":1,"entrance":1},
  {"from":"M2","to":"Belt","exit":1,"entrance":1},{"from":"Belt","to":"Out","exit":1,"entrance":1}],
  "scenarios":[
  {"name":"Without breakdowns","changes":[{"all":true,"attribute":"breakdowns","value":"off"}]},
  {"name":"A bad month","length":"8h","warm_up":"2h","observations":3,"changes":[
    {"classes":["Machine"],"attribute":"availability","value":"80%"},
    {"objects":["M2","Belt"],"attribute":"process_time","value":"-10%"},
    {"objects":["Belt"],"attribute":"speed","value":"-10%"}]}],
  "expectations":[
  {"id":"output","text":"Out.throughput_per_hour since start >= 1/h","scenarios":["A bad month"]},
  {"id":"up","text":"every Machine.availability since start > 1%","scenarios":["A bad month"]},
  {"id":"late","text":"Out.throughput_per_hour last 1h >= 1/h","scenarios":["A bad month"]},
  {"id":"elsewhere","text":"M1.working_share since start >= 70%","scenarios":["Without breakdowns"]}]}"#;
const WITHOUT: &str = "Without breakdowns";
const BAD: &str = "A bad month";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-playing-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let text = LINE.replace("\"M2\",\"Belt\"", "\"M2\"");
        Folder(path).call("write_model", json!({ "path": "line.json", "text": text }))
    }

    /// Changes the file as an operation outside the window does.
    fn call(self, operation: &str, input: Value) -> Folder {
        self.change(operation, input);
        self
    }

    fn change(&self, operation: &str, input: Value) {
        Catalogue::open(for_tests::settings(&self.0, Source::Cli)).unwrap().call(operation, input).unwrap_or_else(|error| panic!("{operation}: {error}"));
    }

    fn open(&self) -> Workspace {
        let mut workspace = Workspace::open_with(for_tests::settings(&self.0, Source::Ui));
        assert!(workspace.open_model("line.json"));
        workspace
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hours(hours: u64) -> SimTime {
    SimTime::from_secs(hours * 3_600)
}

/// Runs the workspace's session to `t` and gives its state there.
fn played(workspace: &Workspace, t: SimTime) -> RunState {
    let clock = FakeClock::default();
    let session = workspace.session(clock.clone());
    session.set_speed(1_000.0).unwrap();
    session.set_end_time(Some(t)).unwrap();
    session.start().unwrap();
    session.sync().unwrap();
    clock.set(Duration::from_secs(1_000_000));
    while !session.outputs().try_iter().any(|output| output == SessionOutput::Status(SessionStatus::ReachedEnd)) {
        session.sync().unwrap();
    }
    session.request_state().unwrap();
    session.sync().unwrap();
    let state = session.outputs().try_iter().find_map(|output| match output {
        SessionOutput::State(state) => Some(state),
        _ => None,
    });
    state.expect("a state")
}

/// What Results shows of the run at `t`, or before Init.
fn beside(workspace: &Workspace, t: Option<SimTime>) -> Beside {
    let mut view = ViewState::new(workspace.description());
    if let Some(t) = t {
        view.observe(&SessionOutput::State(played(workspace, t)), Duration::ZERO);
    }
    let status = workspace.status().unwrap();
    workspace.beside_the_last_check(view.full_state(), view.results().as_ref(), Some(&status)).expect("a scenario plays")
}

fn at(workspace: &Workspace, name: &str) -> usize {
    workspace.model().instances.iter().position(|instance| instance.name == name).unwrap()
}

fn playing(workspace: &Workspace) -> Option<&str> {
    workspace.playing().map(|playing| playing.name.as_str())
}

#[test]
fn a_scenario_plays_with_its_values_and_measures_from_the_end_of_its_warm_up() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    workspace.set_seed(7);
    let as_it_is = played(&workspace, hours(10));
    assert_eq!(as_it_is.statistics_since, SimTime::ZERO);

    workspace.play(Some(BAD));
    assert_eq!(playing(&workspace), Some(BAD));
    let state = played(&workspace, hours(10));
    // The same run a check makes with that seed.
    let mut check = workspace.model().in_scenario(BAD).unwrap().unwrap().model.to_description().build(7);
    check.set_measuring_period(Some(DEFAULT_MEASURING_PERIOD));
    check.init().unwrap();
    check.advance_to(hours(2)).unwrap();
    check.clear_statistics();
    check.advance_to(hours(10)).unwrap();
    let check = check.state();
    assert_eq!(state.statistics_since, hours(2));
    for (played, checked) in state.objects.iter().zip(&check.objects) {
        assert_eq!(played.statistics, checked.statistics, "object {}", played.id);
    }
    assert_ne!(state.objects[1].statistics, as_it_is.objects[1].statistics);

    workspace.play(None);
    assert_eq!(playing(&workspace), None);
    assert_eq!(played(&workspace, hours(10)), as_it_is, "the model as it is again");
}

#[test]
fn an_object_window_says_which_of_its_values_come_from_the_scenario() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    let changes = |workspace: &Workspace, name: &str| workspace.changed_in_play(at(workspace, name));
    assert!(changes(&workspace, "M2").is_empty(), "nothing while the model runs as it is");
    workspace.play(Some(BAD));
    assert_eq!(changes(&workspace, "M1"), [r#"availability 80% in "A bad month", 97% in the model"#]);
    assert_eq!(changes(&workspace, "M2"), [r#"availability 80% in "A bad month", 97% in the model"#, r#"process_time 45s in "A bad month", 50s in the model"#]);
    assert_eq!(changes(&workspace, "Belt"), [r#"speed 0.45 in "A bad month", 0.5 in the model"#]);
    assert!(changes(&workspace, "Out").is_empty());
    workspace.play(Some(WITHOUT));
    assert_eq!(changes(&workspace, "M2"), [r#"No breakdowns in "Without breakdowns""#]);
    assert!(changes(&workspace, "Belt").is_empty(), "it has none anyway");
}

#[test]
fn results_show_each_figure_in_the_run_so_far_beside_the_last_check() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    workspace.play(Some(BAD));
    let before = beside(&workspace, None);
    assert_eq!((before.heading.as_str(), before.so_far.as_str(), before.last_check.as_str()), ("A bad month, played on the canvas", "", "Last check"));
    let named: Vec<(&str, &str, Option<u32>)> = before.figures.iter().map(|line| (line.subject.as_str(), line.figure.as_str(), line.object)).collect();
    assert_eq!(named, [("Out", "throughput_per_hour", Some(4)), ("every Machine", "availability", None), ("Out", "throughput_per_hour", Some(4))], "only what counts in it");
    assert_eq!(before.figures[0].live, Live::NotYet);
    assert_eq!(before.figures[0].last.found, None);
    assert_eq!(before.notes, [("It hasn't been checked yet: run it in What the model must do.".to_string(), Tone::Note)]);

    let warming_up = beside(&workspace, Some(hours(1)));
    assert_eq!(warming_up.so_far, "warming up: its figures start afresh at 2h");
    assert_eq!(warming_up.figures[0].live, Live::NotYet);

    workspace.run_scenarios(&[BAD.to_string()]).unwrap();
    workspace.wait_for_runs();
    let run = beside(&workspace, Some(hours(10)));
    assert_eq!((run.so_far.as_str(), run.last_check.as_str()), ("one run, 8 h so far", "Last check, average of 3 runs of 8 h"));
    let [output, up, late] = &run.figures[..] else { panic!("{run:#?}") };
    assert!(matches!(&output.live, Live::Read(value) if value.contains(" ± ") && value.ends_with(" an hour")), "{output:#?}");
    assert!(output.last.found.as_ref().unwrap().ends_with(" an hour"), "{output:#?}");
    assert_eq!(output.last.verdict, Some(("met ≥ 1".to_string(), Tone::Met)));
    assert_eq!(up.live, Live::Read("2 of 2 so far".to_string()));
    assert_eq!(up.last.verdict, Some(("met > 1%".to_string(), Tone::Met)));
    assert_eq!(late.live, Live::OnlyInACheck, "the last hour of a run that goes on isn't one");
    assert_eq!(run.notes, [("One run can differ a lot from the average: judge the model by the last check.".to_string(), Tone::Quiet)]);

    // The model changes: what the check found stays, marked as from before.
    workspace.set_attribute("In", "interval", json!("00:01:10"), false).unwrap();
    workspace.check();
    let since = beside(&workspace, Some(hours(3)));
    assert_eq!(since.last_check, "Last check");
    assert_eq!(since.figures[0].last.verdict, Some(("met ≥ 1 before a change".to_string(), Tone::Quiet)));
    assert_eq!(since.notes[0], ("The model or the scenario changed since the last check: run it again to compare.".to_string(), Tone::Note));
}

#[test]
fn a_scenario_no_expectation_counts_in_says_so() {
    let folder = Folder::new().call("add_scenario", json!({ "path": "line.json", "name": "Empty" }));
    let mut workspace = folder.open();
    workspace.play(Some("Empty"));
    let beside = beside(&workspace, None);
    assert!(beside.figures.is_empty());
    assert_eq!(beside.notes, [("No expectation counts in this scenario yet, so there is no figure to compare.".to_string(), Tone::Quiet)]);
}

#[test]
fn a_scenario_with_a_problem_cant_run_and_says_why() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    workspace.play(Some(BAD));
    // Its row for the Belt reaches nothing once the Belt is gone.
    workspace.remove_instances(&["Belt".to_string()], false).unwrap();
    workspace.check();
    workspace.apply_pending();
    let why = workspace.cannot_play().expect("it can't run");
    assert!(why.starts_with(r#""A bad month" can't run: "#), "{why}");
    let mut view = ViewState::new(workspace.description());
    view.set_cannot_play(workspace.cannot_play());
    assert!(!view.allows(Control::Init) && !view.allows(Control::Start));
    assert!(view.allows_seed(), "another can be chosen");
    assert_eq!(view.fix_first(), Some(why));
    workspace.play(None);
    assert_eq!(workspace.cannot_play(), None);
}

#[test]
fn the_scenario_played_stays_through_changes_and_a_rename_and_goes_with_it() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    workspace.play(Some(BAD));
    let scenario = workspace.model().scenarios[1].clone();
    let renamed = ScenarioEdit { name: "A very bad month".to_string(), ..ScenarioEdit::of(&scenario, false) };
    workspace.change_scenario(BAD, &renamed, false).unwrap();
    workspace.check();
    // The run in progress goes on as it began, compared with its scenario under the new name.
    assert_eq!(playing(&workspace), Some(BAD));
    assert!(beside(&workspace, None).figures[0].last.verdict.is_none());
    assert_eq!(beside(&workspace, None).notes[0].0, "It hasn't been checked yet: run it in What the model must do.");
    workspace.apply_pending();
    assert_eq!(playing(&workspace), Some("A very bad month"));

    for id in ["output", "up", "late"] {
        workspace.remove_line(id, false).unwrap();
    }
    workspace.remove_scenario("A very bad month", false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(playing(&workspace), None, "the model as it is, once it is gone");

    workspace.play(Some(WITHOUT));
    assert!(workspace.open_model("line.json"));
    assert_eq!(playing(&workspace), None, "a model opens as it is");
}

/// A line on an attribute of the user's own (ADR 0044) is judged and worded as the check does it.
#[test]
fn a_line_on_an_own_attribute_says_how_the_run_stands_and_against_what() {
    let folder = Folder::new();
    let mut model: Value = serde_json::from_str(&for_tests::read_in(&folder.0, "line.json")).unwrap();
    model["enums"] = json!({ "Mode": ["manual", "automatic"] });
    model["classes"][0]["attributes"]["own_attributes"] = json!({ "wear": { "type": "Share", "default": "20%" }, "mode": { "type": "Mode" } });
    model["instances"][2]["attributes"]["wear"] = json!("90%");
    model["instances"][2]["attributes"]["mode"] = json!("automatic");
    let line = |id: &str, text: &str| json!({ "id": id, "text": text, "scenarios": [BAD] });
    model["expectations"] = json!([
        line("worn", "every Machine.wear now <= 80%"),
        line("one", "M1.wear now <= 80%"),
        line("by-hand", "M1.mode now = manual"),
        line("too", "M2.mode now = manual"),
    ]);
    let folder = folder.call("write_model", json!({ "path": "line.json", "text": model.to_string(), "overwrite": true }));
    let mut workspace = folder.open();
    workspace.play(Some(BAD));
    workspace.run_scenarios(&[BAD.to_string()]).unwrap();
    workspace.wait_for_runs();
    let run = beside(&workspace, Some(hours(3)));
    let live: Vec<(&str, &Live)> = run.figures.iter().map(|line| (line.figure.as_str(), &line.live)).collect();
    let read = |text: &str| Live::Read(text.to_string());
    assert_eq!(live, [("wear", &read("1 of 2 so far")), ("wear", &read("20%")), ("mode", &read("manual")), ("mode", &read("not manual"))]);
    let verdicts: Vec<&str> = run.figures.iter().map(|line| line.last.verdict.as_ref().unwrap().0.as_str()).collect();
    assert_eq!(verdicts, ["not met ≤ 80%", "met ≤ 80%", "met = manual", "not met = manual"]);
    assert_eq!(run.figures[1].last.found.as_deref(), Some("20%"));
    assert_eq!(run.figures[2].last.found, None);
}
