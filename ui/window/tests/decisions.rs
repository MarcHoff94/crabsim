//! An MU's decisions in an object window (ADR 0030's decision record, spec issue 162's PR 6): the
//! workspace's model run in a live session on a fake clock, its picture keeping each MU's decisions,
//! worded with the open model's names, and the window's choice of the MU to show. No window.

mod common;

use common::FakeClock;
use crabsim::Clock;
use crabsim_catalogue::{for_tests, Source};
use crabsim_window::decisions::{none, shown};
use crabsim_window::inspector::Inspector;
use crabsim_window::view::ViewState;
use crabsim_window::workspace::Workspace;
use std::path::PathBuf;
use std::time::Duration;

/// A models folder of its own, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("crabsim-ui-decisions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Totes every 10 s into a Split sending one to Line B while Line A, working 25 s, holds one, else
/// to Line A, then Out; and frames, which Line A works 40 s on.
const SPLIT: &str = r#"{"format_version":3,"classes":[
  {"name":"Frame","parent":"MU","attributes":{"length":1.2}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Split","class":"Station","position":{"x":4,"y":0},"attributes":{"process_time":"0","distribution":{"rules":[
    "when Line A.mus now >= 1 then to Line B","otherwise to Line A"],"default":"round_robin"}}},
  {"name":"Line A","class":"Station","position":{"x":8,"y":2},"attributes":{"process_time":{"rules":["when class = Frame then 40s"],"default":"25s"}}},
  {"name":"Line B","class":"Station","position":{"x":8,"y":-2},"attributes":{"process_time":"1"}},
  {"name":"Out","class":"Drain","position":{"x":12,"y":0}}],"connections":[
  {"from":"In","to":"Split","exit":1,"entrance":1},
  {"from":"Split","to":"Line A","exit":1,"entrance":1},
  {"from":"Split","to":"Line B","exit":2,"entrance":1},
  {"from":"Line A","to":"Out","exit":1,"entrance":1},
  {"from":"Line B","to":"Out","exit":1,"entrance":2}]}"#;

#[test]
fn an_mu_held_shows_what_decided_where_it_went_and_its_process_time() {
    let folder = Folder::new("held");
    for_tests::put_in(&folder.0, "split.json", SPLIT);
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("split.json"));
    let mut view = ViewState::new(workspace.description());
    let clock = FakeClock::default();
    let session = workspace.session(clock.clone());
    session.start().unwrap();
    session.sync().unwrap();
    clock.set(Duration::from_secs(15));
    session.sync().unwrap();
    for output in session.outputs().try_iter() {
        view.observe(&output, clock.elapsed());
    }
    let line_a = view.objects().iter().position(|object| object.name == "Line A").unwrap() as u32;
    let held = view.inspection_of(line_a).unwrap().contents;
    let mu = held[0];

    // The window shows the MU clicked while the object holds it, and folds it on a second click.
    let mut inspector = Inspector::new(7);
    assert_eq!(inspector.mu_shown_in(&held), None);
    inspector.toggle_mu(mu);
    assert_eq!(inspector.mu_shown_in(&held), Some(mu));
    assert_eq!(inspector.mu_shown_in(&[]), None, "not once it has gone");
    inspector.toggle_mu(mu);
    assert_eq!(inspector.mu_shown_in(&held), None);

    // Its decisions, the latest first: Line A's process time, the Split's choice, then the
    // Source's own strategy passing it on.
    let decisions = shown(view.picture().decisions_of(mu), workspace.decision_names());
    assert_eq!(decisions.len(), 3, "{decisions:?}");
    assert_eq!(decisions[0].heading, "00:00:10 at Line A, by process-time lines, no line held");
    assert_eq!(decisions[0].read, vec!["class = MU"]);
    assert_eq!(decisions[0].answer, "its own process time, 00:00:25");
    assert_eq!(decisions[1].heading, "00:00:10 at Split, by rules, line 2");
    assert_eq!(decisions[1].line.as_deref(), Some("otherwise to Line A"));
    assert_eq!(decisions[1].read, vec!["Line A.mus now = 0"]);
    assert_eq!(decisions[1].answer, "to Line A, and it went to Line A");
    assert_eq!(decisions[2].heading, "00:00:10 at In, by its own strategy");
    assert_eq!(decisions[2].answer, "round robin: offered to Split, which took it, and it went to Split");

    assert!(shown(view.picture().decisions_of(9_999), workspace.decision_names()).is_empty());
    assert!(none(9_999).contains("MU 9999"));
}
