//! A model with problems in the window (ADR 0041, spec issue 353, PR E3): it opens and is drawn as
//! far as it can be read, what each problem is about is marked, it can be changed by hand and never
//! runs until its problems are fixed. No window, as in the other UI tests.

use crabsim::Position;
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::NoKind;
use crabsim_window::flaws::{fix_first, placeholder_label, why_placeholder};
use crabsim_window::table_columns::ColumnsForm;
use crabsim_window::run_tables::Shown;
use crabsim_window::tables::{self, copy, Cell, Opened, Selection};
use crabsim_window::view::{Control, JumpProblem, MarkedOn, ViewState};
use crabsim_window::workspace::{ModelChange, Refusal, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Three objects in a line, without a problem.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"Station","position":{"x":5,"y":0},"attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain","position":{"x":10,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Out","exit":1,"entrance":1}]}"#;

/// The same with three problems: a class that isn't there, a process time that is none, and a
/// connection out of a Drain.
const BROKEN: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Work","class":"CNC mill","position":{"x":5,"y":0}},
  {"name":"Test","class":"Station","position":{"x":10,"y":0},"attributes":{"process_time":"soon"}},
  {"name":"Out","class":"Drain","position":{"x":15,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Test","exit":1,"entrance":1},
  {"from":"Test","to":"Out","exit":1,"entrance":1},
  {"from":"Out","to":"Test","exit":1,"entrance":2}]}"#;

/// A models folder of its own, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-problems-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    /// Writes a model past crabsim, as a text editor would, and accepts it as the user does:
    /// crabsim itself saves no connection out of a Drain, which `BROKEN` has.
    fn save(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
        let user = Catalogue::open(Settings::new(&self.0, Source::Cli)).unwrap();
        user.call("adopt_model", json!({ "path": path })).unwrap();
    }

    fn open(&self, path: &str) -> Workspace {
        let mut workspace = Workspace::open(&self.0);
        assert!(workspace.open_model(path), "{path} opens: {:?}", workspace.take_unread());
        workspace
    }

    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The view the window makes of the model open, as `replace_session` does.
fn view_of(workspace: &Workspace) -> ViewState {
    let mut view = ViewState::new(workspace.description());
    view.set_shapes(workspace.shapes());
    if let Some(flaws) = workspace.flaws() {
        view.set_flaws(flaws);
    }
    view.set_exit_lists(workspace.exit_lists());
    view.set_end_fits(workspace.end_fits());
    view
}

fn problems(workspace: &Workspace) -> Vec<String> {
    workspace.flaws().map(|flaws| flaws.issues.iter().map(|issue| issue.words()).collect()).unwrap_or_default()
}

/// How many problems the models list gives a file.
fn listed(workspace: &Workspace, path: &str) -> usize {
    workspace.models().iter().find(|entry| entry.path == path).unwrap().problems
}

/// Uses the file as it is now, as the window does the frame after a change.
fn use_the_change(workspace: &mut Workspace) -> Vec<String> {
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending()
}

// ---------- Opening and drawing one ----------

#[test]
fn a_model_with_problems_opens_and_is_drawn_whole() {
    let folder = Folder::new("open");
    folder.save("line.json", BROKEN);
    let workspace = folder.open("line.json");
    assert_eq!(workspace.opened(), Some("line.json"));

    let flaws = workspace.flaws().expect("it has problems");
    assert_eq!(flaws.issues.len(), 3, "{:?}", problems(&workspace));
    assert_eq!(flaws.placeholders.iter().map(|placeholder| (placeholder.id, placeholder.why.clone())).collect::<Vec<_>>(), [(1, NoKind::Missing("CNC mill".into()))]);

    let view = view_of(&workspace);
    let names: Vec<&str> = view.objects().iter().map(|object| object.name.as_str()).collect();
    assert_eq!(names, ["In", "Work", "Test", "Out"]);
    assert_eq!(view.objects()[2].centre.x, 10.0, "each where the file places it");
    let connections: Vec<(u32, u32)> = view.connections().iter().map(|connection| (connection.from, connection.to)).collect();
    assert_eq!(connections, [(0, 1), (1, 2), (2, 3), (3, 2)], "also the one a run can't have");
}

#[test]
fn an_object_whose_class_is_missing_is_a_placeholder_with_the_classs_name() {
    let folder = Folder::new("placeholder");
    folder.save("line.json", BROKEN);
    let workspace = folder.open("line.json");
    let view = view_of(&workspace);
    let why = view.placeholder(1).expect("Work is one");
    assert_eq!(placeholder_label(why), "CNC mill");
    assert_eq!(why_placeholder(why), "There is no class CNC mill");
    assert_eq!(view.hover_text(1), "Work: There is no class CNC mill");
    assert_eq!(view.placeholder(2), None, "one with a bad value is drawn as what it is");

    let object = &view.objects()[1];
    let dashes = object.dashed_outline();
    let corners = object.outline(0.0);
    assert!(dashes.len() >= 8, "at least two dashes a side: {}", dashes.len());
    for corner in corners {
        assert!(dashes.iter().any(|(start, _)| *start == corner), "a dash begins at each corner");
    }
}

/// A class whose own attributes don't read, and an object giving one of them what it can't be: each
/// is said, and the windows of both still show what can be read (ADR 0044).
#[test]
fn own_attributes_with_problems_are_said_and_the_rest_shows() {
    let folder = Folder::new("own");
    let broken = json!({
        "format_version": 5,
        "classes": [{ "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "tool_wear": { "type": "Share", "default": "20%" }, "size": { "type": "Shoe" } } } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "10" } },
            { "name": "Work", "class": "Press", "position": { "x": 5, "y": 0 }, "attributes": { "tool_wear": "rather worn", "colour": "red" } },
            { "name": "Out", "class": "Drain", "position": { "x": 10, "y": 0 } }],
        "connections": [{ "from": "In", "to": "Work", "exit": 1, "entrance": 1 }, { "from": "Work", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    folder.save("own.json", &broken.to_string());
    let workspace = folder.open("own.json");
    let said = problems(&workspace).join("\n");
    for word in ["Shoe", "rather worn", "colour"] {
        assert!(said.contains(word), "{word} in {said}");
    }
    assert!(workspace.attributes("Work").unwrap().iter().any(|view| view.attribute == "tool_wear"));
    assert!(workspace.class_attributes("Press").unwrap().iter().any(|view| view.attribute == "own_attributes"));
}

#[test]
fn a_file_that_isnt_json_opens_showing_its_problem_and_no_objects() {
    let folder = Folder::new("not-json");
    folder.save("line.json", LINE);
    std::fs::write(folder.0.join("torn.json"), "{ \"instances\": [").unwrap();
    let mut workspace = folder.open("torn.json");
    let flaws = workspace.flaws().unwrap();
    assert!(flaws.not_json);
    assert_eq!(flaws.issues.len(), 1);
    assert!(!view_of(&workspace).has_model());
    assert_eq!(view_of(&workspace).problems(), 1);

    assert!(workspace.open_model("line.json"));
    assert_eq!(workspace.flaws(), None, "a model that runs has none");
    assert_eq!(view_of(&workspace).problems(), 0);
}

#[test]
fn a_file_that_cant_be_read_leaves_the_model_open_and_says_why_once() {
    let folder = Folder::new("gone");
    folder.save("line.json", LINE);
    let mut workspace = folder.open("line.json");
    assert!(!workspace.open_model("other.json"));
    assert_eq!(workspace.opened(), Some("line.json"));
    assert_eq!(workspace.take_unread().map(|unread| unread.path), Some("other.json".to_string()));
    assert_eq!(workspace.take_unread(), None);

    std::fs::remove_file(folder.0.join("line.json")).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::CantBeRead));
    assert_eq!(workspace.check(), None, "said once");
    assert_eq!(workspace.description().object_count(), 3, "the model drawn stays");
    std::fs::write(folder.0.join("line.json"), LINE).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed), "back again");
}

// ---------- Counting and marking them ----------

#[test]
fn the_list_the_top_bar_and_validate_count_the_same_problems() {
    let folder = Folder::new("counts");
    folder.save("line.json", BROKEN);
    // A code module that isn't there is a problem too, which only the folder can tell.
    folder.save("coded.json", &LINE.replace("\"process_time\":\"8\"", "\"process_time\":\"8\",\"on_entry\":{\"code\":{\"function\":\"nowhere.count\"}}"));
    let mut workspace = Workspace::open(&folder.0);
    for (path, count) in [("line.json", 3), ("coded.json", 1)] {
        assert_eq!(listed(&workspace, path), count, "{path} in the list before it is opened");
        assert!(workspace.open_model(path));
        assert_eq!(listed(&workspace, path), count, "{path} in the list");
        assert_eq!(workspace.problem_count(), count, "{path} in the top bar: {:?}", problems(&workspace));
        assert_eq!(view_of(&workspace).problems(), count, "{path} on the canvas");
        let validated: Vec<_> = workspace.validate().unwrap().into_iter().filter(|issue| !issue.warning).collect();
        assert_eq!(validated, workspace.flaws().unwrap().issues, "{path} in Validate");
    }
}

#[test]
fn each_problem_knows_what_it_is_about() {
    let folder = Folder::new("about");
    let text = BROKEN.replace("{\"format_version\":3,", r#"{"format_version":3,"classes":[{"name":"Slow","parent":"Station","attributes":{"capacity":"many"}}],"#);
    folder.save("line.json", &text);
    let workspace = folder.open("line.json");
    let flaws = workspace.flaws().unwrap();
    assert_eq!(flaws.issues.len(), 4, "{:?}", problems(&workspace));

    let placeholder = flaws.of_instance(1);
    assert_eq!((placeholder.len(), placeholder[0].attribute()), (1, None));
    let test = flaws.of_instance(2);
    assert_eq!((test.len(), test[0].attribute().as_deref()), (1, Some("process_time")), "in its window it stands under the attribute");
    let class = flaws.of_class("Slow");
    assert_eq!((class.len(), class[0].attribute().as_deref()), (1, Some("capacity")));
    assert_eq!(flaws.of_connection(3, 2).len(), 1);
    assert!(flaws.of_instance(3).is_empty(), "the connection's problem is on its line, not on the Drain");
}

#[test]
fn marks_stand_on_each_object_and_connection_with_a_problem_and_follow_them() {
    let folder = Folder::new("marks");
    folder.save("line.json", BROKEN);
    let workspace = folder.open("line.json");
    let mut view = view_of(&workspace);
    let marked: Vec<MarkedOn> = view.problem_marks().iter().map(|(_, mark)| mark.on).collect();
    assert_eq!(marked.len(), 3);
    for on in [MarkedOn::Object(1), MarkedOn::Object(2), MarkedOn::Connection(3, 2)] {
        assert!(marked.contains(&on), "{on:?} in {marked:?}");
    }
    assert!(view.problem_mark_of(1).unwrap().hover().contains("CNC mill"));
    assert_eq!(view.problem_mark_of(0), None);

    let at = |view: &ViewState, on: MarkedOn| view.problem_marks().into_iter().find(|(_, mark)| mark.on == on).unwrap().0;
    let object = &view.objects()[2];
    let corner = at(&view, MarkedOn::Object(2));
    assert_eq!((corner.x, corner.y), (object.centre.x - object.length / 2.0, object.centre.y + object.width / 2.0), "its top left corner");
    let line = at(&view, MarkedOn::Connection(3, 2));
    let drawn = view.connections().iter().find(|line| (line.from, line.to) == (3, 2)).unwrap();
    assert_eq!((line.x, line.y), ((drawn.start.x + drawn.end.x) / 2.0, (drawn.start.y + drawn.end.y) / 2.0), "halfway along it");

    let centre = view.objects()[2].centre;
    view.move_object(2, crabsim_window::view::Point { x: centre.x, y: centre.y + 4.0 });
    assert_eq!(at(&view, MarkedOn::Object(2)).y, corner.y + 4.0, "it follows the object dragged");
    assert!(at(&view, MarkedOn::Connection(3, 2)).y > line.y, "and its line");
}

#[test]
fn a_mark_says_its_first_problem_and_how_many_more_there_are() {
    let folder = Folder::new("several");
    folder.save("line.json", &LINE.replace(r#""process_time":"8""#, r#""process_time":"soon","capacity":"many","colour":"red""#));
    let workspace = folder.open("line.json");
    let view = view_of(&workspace);
    assert_eq!(view.problem_marks().len(), 1, "one mark for them all");
    let hover = view.problem_mark_of(1).unwrap().hover();
    let first = &workspace.flaws().unwrap().issues[0].message;
    assert_eq!(hover, format!("{first}\nand 2 more problems"));
}

#[test]
fn a_connection_that_has_no_line_marks_the_object_at_its_end() {
    let folder = Folder::new("lineless");
    folder.save("line.json", &LINE.replace(r#"{"from":"Work","to":"Out","exit":1,"entrance":1}"#, r#"{"from":"Work","to":"Nowhere","exit":1,"entrance":1}"#));
    let workspace = folder.open("line.json");
    let view = view_of(&workspace);
    assert_eq!(view.connections().len(), 1);
    assert!(view.problem_mark_of(1).is_some(), "{:?}", view.problem_marks());
}

// ---------- Nothing runs ----------

#[test]
fn a_model_with_problems_runs_nothing_and_says_what_to_do() {
    let folder = Folder::new("greyed");
    folder.save("line.json", BROKEN);
    let view = view_of(&folder.open("line.json"));
    for control in [Control::Init, Control::Start, Control::Halt, Control::Reset, Control::StepBack, Control::StepForward] {
        assert!(!view.allows(control), "{control:?}");
    }
    assert_eq!(view.jump_target("1h"), Err(JumpProblem::HasProblems));
    assert_eq!(view.fix_first().as_deref(), Some("Fix the model's 3 problems to run it"));
    assert_eq!(fix_first(1, "check"), "Fix the model's problem to check it");
    assert!(view.allows_building(), "but it can be changed");

    folder.save("line.json", LINE);
    let view = view_of(&folder.open("line.json"));
    assert!(view.allows(Control::Init) && view.allows(Control::Start));
    assert_eq!(view.fix_first(), None);
}

#[test]
fn a_run_goes_on_with_its_model_and_the_new_one_waits_with_its_problems() {
    let folder = Folder::new("running");
    folder.save("line.json", LINE);
    let mut workspace = folder.open("line.json");
    std::fs::write(folder.0.join("line.json"), BROKEN).unwrap();
    assert_eq!(workspace.check(), Some(ModelChange::Changed));

    assert!(workspace.has_pending(), "Reset takes it");
    assert_eq!(workspace.description().object_count(), 3, "the run's model stays");
    assert_eq!(workspace.flaws(), None, "and has no problems");
    assert_eq!(view_of(&workspace).problem_marks().len(), 0);
    assert_eq!(workspace.problem_count(), 3, "while the top bar counts the file's");
    let out = workspace.validate().unwrap().into_iter().find(|issue| issue.connection.is_some() || issue.name.as_deref() == Some("Test"));
    assert_eq!(out.and_then(|issue| issue.instance), None, "Test isn't in the model drawn, so nothing is selected for it");

    workspace.apply_pending();
    assert_eq!(workspace.description().object_count(), 4);
    assert_eq!(view_of(&workspace).problems(), 3);
}

#[test]
fn the_session_of_a_model_with_problems_does_nothing_when_told_to_run() {
    let folder = Folder::new("session");
    folder.save("line.json", BROKEN);
    let workspace = folder.open("line.json");
    let mut view = view_of(&workspace);
    let session = workspace.session(crabsim::WallClock::new());
    session.set_breakpoints(vec![crabsim::Breakpoint { object: Some(3), ..Default::default() }]).unwrap();
    session.step_forward().unwrap();
    session.request_state().unwrap();
    session.sync().unwrap();
    for output in session.outputs().try_iter() {
        view.observe(&output, std::time::Duration::ZERO);
    }
    for id in 0..view.objects().len() as u32 {
        view.shade(id);
        view.inspection_of(id);
        view.hover_text(id);
    }
}

// ---------- Changing one by hand ----------

/// How many steps undo has.
fn steps(workspace: &Workspace) -> usize {
    workspace.history().unwrap().entries.len()
}

#[test]
fn every_gesture_on_a_model_with_problems_is_one_step_of_undo() {
    let folder = Folder::new("gestures");
    folder.save("line.json", BROKEN);
    let mut workspace = folder.open("line.json");
    let at_first = folder.text("line.json");
    type Gesture = (&'static str, fn(&mut Workspace) -> Result<(), Refusal>);
    let gestures: [Gesture; 9] = [
        ("move", |workspace| workspace.move_instances(&[("Work".into(), Position { x: 5.0, y: 3.0, z: 0.0 }), ("Test".into(), Position { x: 10.0, y: 3.0, z: 0.0 })], false)),
        ("place", |workspace| workspace.add_instance("Buffer", Position { x: 7.0, y: 9.0, z: 0.0 }, false).map(|_| ())),
        ("connect", |workspace| workspace.connect("In", "Test", false)),
        ("value", |workspace| workspace.set_attribute("In", "interval", json!("20"), false)),
        ("rename", |workspace| workspace.rename_instance("Test", "Check", false)),
        ("derive", |workspace| workspace.derive_class("Station", "Slow", false)),
        ("line", |workspace| workspace.run_commands("add Station", None, (0.0, 12.0), false).map(|_| ())),
        ("disconnect", |workspace| workspace.disconnect("Work", "Check", false)),
        ("remove", |workspace| workspace.remove_instance("Work", false)),
    ];
    let before = steps(&workspace);
    let count = gestures.len();
    for (done, (what, gesture)) in gestures.into_iter().enumerate() {
        gesture(&mut workspace).unwrap_or_else(|refusal| panic!("{what}: {refusal}"));
        use_the_change(&mut workspace);
        assert_eq!(steps(&workspace), before + done + 1, "{what} is one step");
        assert!(workspace.flaws().is_some(), "{what} left the other problems");
    }
    workspace.undo(count, false).unwrap();
    assert_eq!(folder.text("line.json"), at_first, "and undo takes each back");
}

#[test]
fn a_change_that_would_add_a_problem_is_refused_and_one_that_mends_one_is_saved() {
    let folder = Folder::new("refused");
    folder.save("line.json", BROKEN);
    let mut workspace = folder.open("line.json");
    let before = folder.text("line.json");
    let refused = workspace.set_attribute("In", "interval", json!("often"), false).unwrap_err();
    assert!(matches!(&refused, Refusal::Invalid(why) if why.contains("interval")), "{refused}");
    assert!(!refused.to_string().contains("CNC mill"), "only what it would add is named: {refused}");
    assert_eq!(folder.text("line.json"), before, "nothing is saved");

    workspace.set_attribute("Test", "process_time", json!("8"), false).unwrap();
    assert_eq!(use_the_change(&mut workspace), ["Test"], "what lights up");
    assert_eq!(workspace.problem_count(), 2);
    workspace.disconnect("Out", "Test", false).unwrap();
    use_the_change(&mut workspace);
    workspace.set_class("Work", "Station", false).unwrap();
    use_the_change(&mut workspace);
    assert_eq!(workspace.flaws(), None, "the last one mended, it runs");
    assert!(view_of(&workspace).allows(Control::Init));
}

/// Marcus, 2026-12-22: crabsim must not let the user give a Drain a successor.
#[test]
fn no_gesture_gives_a_drain_a_successor() {
    let folder = Folder::new("drain-successor");
    folder.save("line.json", LINE);
    // One that has such a connection already, written by hand or by an agent, gets no second.
    folder.save("broken.json", BROKEN);
    for path in ["line.json", "broken.json"] {
        let mut workspace = folder.open(path);
        let before = folder.text(path);
        let view = view_of(&workspace);
        let id = |name: &str| view.objects().iter().find(|object| object.name == name).unwrap().id;
        assert_eq!(view.handle_of(id("Out")), None, "a Drain has no handle to drag from in {path}");

        let refused = |what: &str, done: Result<(), String>| {
            let why = done.expect_err(&format!("{what} in {path}"));
            assert!(why.contains("Drain"), "{what} in {path} says why: {why}");
        };
        refused("a drag", workspace.connect("Out", "Work", false).map_err(|refusal| refusal.to_string()));
        refused("a command", workspace.run_commands("connect Out > Work", None, (0.0, 0.0), false).map(|_| ()).map_err(|refusal| refusal.to_string()));
        refused("making an object with a successor a Drain", workspace.set_class("In", "Drain", false).map_err(|refusal| refusal.to_string()));
        assert_eq!(folder.text(path), before, "{path} is as it was");
    }
}

#[test]
fn a_value_that_cant_be_read_and_one_its_class_doesnt_have_can_be_taken_off() {
    let folder = Folder::new("take-off");
    folder.save("line.json", &LINE.replace(r#""process_time":"8""#, r#""process_time":"soon","colour":"red""#));
    let mut workspace = folder.open("line.json");
    let about: Vec<String> = workspace.flaws().unwrap().of_instance(1).iter().filter_map(|issue| issue.attribute()).collect();
    assert_eq!(about, ["colour", "process_time"], "in file order, which crabsim keeps by name");
    let shown: Vec<String> = workspace.attributes("Work").unwrap().into_iter().map(|view| view.attribute).collect();
    assert!(shown.contains(&"process_time".to_string()) && !shown.contains(&"colour".to_string()));
    for attribute in about {
        workspace.restore("Work", &attribute, false).unwrap();
        use_the_change(&mut workspace);
    }
    assert!(!folder.text("line.json").contains("colour"));
    assert!(problems(&workspace).iter().all(|problem| !problem.contains("soon")), "{:?}", problems(&workspace));
}

#[test]
fn a_class_whose_parent_is_missing_can_be_derived_from_another() {
    let folder = Folder::new("parent");
    let classed = LINE.replace("{\"format_version\":3,", r#"{"format_version":3,"classes":[{"name":"Mill","parent":"Machine"}],"#).replace(r#""class":"Station""#, r#""class":"Mill""#);
    folder.save("line.json", &classed);
    let mut workspace = folder.open("line.json");
    assert_eq!(view_of(&workspace).placeholder(1).map(placeholder_label), Some("Machine"), "the class that is missing, not the one it names");
    assert_eq!(workspace.flaws().unwrap().of_class("Mill").len(), 1);
    workspace.set_parent("Mill", "Station", false).unwrap();
    use_the_change(&mut workspace);
    assert_eq!(workspace.flaws(), None, "{:?}", problems(&workspace));
}

#[test]
fn a_rename_says_which_lines_it_couldnt_be_carried_into() {
    let folder = Folder::new("not-renamed");
    let text = LINE.replace("{\"format_version\":3,", r#"{"format_version":4,"scenarios":[{"name":"A shift","length":"8h"}],"expectations":[{"id":"busy","text":"workin share of Work between 60 % and 70 %","scenarios":["A shift"]}],"#);
    folder.save("line.json", &text);
    let mut workspace = folder.open("line.json");
    assert_eq!(workspace.problem_count(), 1, "{:?}", problems(&workspace));
    assert_eq!(workspace.flaws().unwrap().issues[0].line.as_deref(), Some("busy"));
    workspace.rename_instance("Work", "Mill", false).unwrap();
    let missed = workspace.take_not_renamed();
    assert!(missed.len() == 1 && missed[0].contains("Work"), "{missed:?}");
    assert!(workspace.take_not_renamed().is_empty(), "said once");
    use_the_change(&mut workspace);
    assert_eq!(workspace.description().name(1), Some("Mill"));
}

// ---------- An agent's changes, and code ----------

#[test]
fn an_agents_changes_show_as_they_land_whether_or_not_they_have_problems() {
    let folder = Folder::new("agent");
    folder.save("line.json", LINE);
    let mut workspace = folder.open("line.json");
    let agent = Catalogue::open(Settings::new(&folder.0, Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a second line", "doing": "adding it" })).unwrap();
    let written = LINE.replace(r#""class":"Station""#, r#""class":"Mill""#);
    agent.call("write_model", json!({ "path": "line.json", "text": written, "overwrite": true })).unwrap();
    assert_eq!(use_the_change(&mut workspace), ["Work"], "what it touched lights up");
    assert_eq!(view_of(&workspace).placeholder(1).map(placeholder_label), Some("Mill"));
    let classed = written.replace("{\"format_version\":3,", r#"{"format_version":3,"classes":[{"name":"Mill","parent":"Station"}],"#);
    agent.call("write_model", json!({ "path": "line.json", "text": classed, "overwrite": true })).unwrap();
    use_the_change(&mut workspace);
    assert_eq!(workspace.flaws(), None);
}

#[test]
fn a_module_built_mends_the_model_without_its_file_changing() {
    let folder = Folder::new("module");
    let coded = LINE.replace(r#""class":"Station","position":{"x":5,"y":0},"attributes":{"process_time":"8"}"#, r#""class":"Station","position":{"x":5,"y":0},"attributes":{"process_time":"8","distribution":{"code":{"function":"routing.shortest_queue"}}}"#);
    folder.save("line.json", &coded);
    let mut workspace = folder.open("line.json");
    let missing = problems(&workspace);
    assert!(missing.iter().any(|problem| problem.contains("routing")), "{missing:?}");
    assert!(!workspace.watched_beside().is_empty(), "an idle window is woken by its code's folders");
    assert_eq!(workspace.check(), None);

    std::fs::create_dir_all(folder.0.join("code")).unwrap();
    std::fs::copy(crabsim_code::testing::routing(), folder.0.join("code/routing.wasm")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    assert_eq!(problems(&workspace), Vec::<String>::new(), "the module is there now, so it runs");
}

// ---------- Any file at all ----------

/// Every model made from `model` by breaking one place of it: taking it out, or putting something
/// in it that doesn't belong there.
fn broken_everywhere(model: &Value) -> Vec<Value> {
    fn places(value: &Value, at: String, into: &mut Vec<String>) {
        match value {
            Value::Object(fields) => fields.iter().for_each(|(key, inner)| {
                let place = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
                into.push(place.clone());
                places(inner, place, into);
            }),
            Value::Array(items) => items.iter().enumerate().for_each(|(index, inner)| {
                let place = format!("{at}/{index}");
                into.push(place.clone());
                places(inner, place, into);
            }),
            _ => {}
        }
    }
    let mut found = Vec::new();
    places(model, String::new(), &mut found);
    let mut broken = Vec::new();
    for place in found {
        for wrong in [None, Some(json!(-7)), Some(json!("Nowhere")), Some(json!([])), Some(json!({ "x": 1e300 })), Some(Value::Null)] {
            let mut copy = model.clone();
            match wrong {
                Some(wrong) => *copy.pointer_mut(&place).unwrap() = wrong,
                None => {
                    let (parent, last) = place.rsplit_once('/').unwrap();
                    match copy.pointer_mut(parent).unwrap() {
                        Value::Object(fields) => drop(fields.shift_remove(&last.replace("~1", "/").replace("~0", "~"))),
                        Value::Array(items) => drop(items.remove(last.parse().unwrap())),
                        _ => unreachable!(),
                    }
                }
            }
            broken.push(copy);
        }
    }
    broken
}

/// What a table's window reads of it, its cells, its columns' form and a copy of it all.
fn read_table(workspace: &Workspace, name: &str) {
    let Ok(opened) = Opened::read(workspace.model(), name) else { return };
    let (rows, width) = (Shown::Model(opened.rows.clone()), opened.columns.columns.len());
    for row in 0..rows.count() {
        for column in 0..width {
            rows.text(&opened, Cell { row, column });
        }
    }
    copy(&opened.rows, &opened.columns, Selection { from: Cell { row: 0, column: 0 }, to: Cell { row: rows.count(), column: width } });
    let _ = ColumnsForm::of(&opened.columns).columns(&tables::Names::new(workspace.model()));
}

/// A model with each kind of object, tables, classes, rules, a path and a work plan.
const VARIED: &str = r#"{"format_version":3,
  "classes":[{"name":"Mill","parent":"Station","attributes":{"capacity":2}},{"name":"Fine mill","parent":"Mill"},{"name":"Car","parent":"MU","attributes":{"length":1.5}},
    {"name":"Press","parent":"Station","attributes":{"own_attributes":{"times":{"type":"Table","columns":[{"name":"Part","type":"Class<MU>"},{"name":"Time","type":"Time"}],"default":[["Car","20s"]]}}}}],
  "instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10","mu_class":"Car"}},
  {"name":"Belt","class":"Conveyor","position":{"x":3,"y":0},"attributes":{"path":[{"straight":4},{"arc":90,"radius":1}],"speed":0.5}},
  {"name":"Cross","class":"CrossConveyor","position":{"x":9,"y":0},"attributes":{"exits":{"left":["Work"],"front":["Out"]}}},
  {"name":"Work","class":"Fine mill","position":{"x":9,"y":5},"attributes":{"process_time":"8","failures":{"availability":95,"mttr":"300"}}},
  {"name":"Store","class":"Buffer","position":{"x":14,"y":5}},
  {"name":"Table","class":"IndexingTable","position":{"x":18,"y":5}},
  {"name":"Forge","class":"Press","position":{"x":18,"y":12},"attributes":{"times":[["Car","25s"]],"process_time":{"table":"Cycle times[this, mu.class]","default":"5s"}}},
  {"name":"Cycle times","class":"Table","position":{"x":0,"y":12},"attributes":{"columns":[{"name":"Part","type":"Class<MU>"},{"object":"Forge","type":"Time"},{"name":"Steps","type":"Table","columns":[{"name":"At","type":"Object"}],"row_index":"none"}],"rows":[["Car","50s",[["Work"]]]],"row_index":"Part","reset_to_default":false}},
  {"name":"Second in","class":"Source","position":{"x":0,"y":5},"attributes":{"interval":"10","orders":"Orders","repeat_orders":true}},
  {"name":"Orders","class":"Order list","position":{"x":8,"y":12},"attributes":{"rows":[["Car",20,null],["MU",5,"08:00:00"]]}},
  {"name":"Pauses","class":"List","position":{"x":4,"y":12},"attributes":{"value_type":"Time","rows":["30s"]}},
  {"name":"Out","class":"Drain","position":{"x":22,"y":0}}],
  "connections":[
  {"from":"In","to":"Belt","exit":1,"entrance":1},
  {"from":"Belt","to":"Cross","exit":1,"entrance":1,"to_side":"back"},
  {"from":"Cross","to":"Work","exit":1,"entrance":1,"from_side":"left"},
  {"from":"Cross","to":"Out","exit":2,"entrance":1,"from_side":"front"},
  {"from":"Work","to":"Store","exit":1,"entrance":1},
  {"from":"Store","to":"Table","exit":1,"entrance":1},
  {"from":"Table","to":"Out","exit":1,"entrance":2},
  {"from":"Second in","to":"Out","exit":1,"entrance":3}]}"#;

#[test]
fn whatever_is_wrong_with_a_file_the_window_draws_it() {
    let folder = Folder::new("anything");
    let model: Value = serde_json::from_str(VARIED).unwrap();
    std::fs::write(folder.0.join("any.json"), VARIED).unwrap();
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("any.json"));
    assert_eq!(Opened::read(workspace.model(), "Cycle times").unwrap().rows.len(), 1, "whole, its tables are read");
    assert_eq!(Opened::read(workspace.model(), "Orders").unwrap().orders.unwrap().sources, ["Second in"]);
    let all = broken_everywhere(&model);
    assert!(all.len() > 500, "{}", all.len());
    let mut flawed = 0;
    for broken in all {
        let text = broken.to_string();
        std::fs::write(folder.0.join("any.json"), &text).unwrap();
        assert!(workspace.open_model("any.json"), "{text}");
        let mut view = view_of(&workspace);
        flawed += usize::from(view.problems() > 0);
        let drawn = view.objects().len();
        assert_eq!(drawn, workspace.model().instances.len(), "{text}");
        for (at, _) in view.problem_marks() {
            assert!(at.x.is_finite() && at.y.is_finite(), "{text}");
        }
        // What the window asks of it: panels, windows and the canvas.
        let _ = (workspace.names(), workspace.classes(), workspace.mu_classes(), workspace.drains(), workspace.destinations(), workspace.validate().unwrap());
        let contents = crabsim_window::libraries::Contents { model: Some(workspace.model()), code: &[], newest: &Default::default(), drafts: &Default::default(), opened: &Default::default() };
        crabsim_window::libraries::rows(&contents, &Default::default());
        for class in &workspace.model().classes {
            crabsim_window::libraries::family(workspace.model(), &class.name);
            let _ = (workspace.built_in_of(&class.name), workspace.class_attributes(&class.name));
            read_table(&workspace, &format!("{}.times", class.name));
        }
        for id in 0..drawn as u32 {
            view.select(Some(id));
            let _ = (view.hover_text(id), view.inspection_of(id), view.handle_of(id));
            let object = &view.objects()[id as usize];
            object.dashed_outline();
            for table in [object.name.clone(), format!("{}.times", object.name)] {
                read_table(&workspace, &table);
            }
            if let Some(attribute) = workspace.attributes(&object.name).ok().as_ref().and_then(|all| all.first()) {
                crabsim_window::attributes::Form::for_attribute(&attribute.attribute, attribute.value.as_ref(), &[], &workspace.names());
            }
            if workspace.class_of(&object.name) == Some("Source") {
                let (names, attributes) = (workspace.names_of_instance(&object.name), workspace.attributes(&object.name).unwrap_or_default());
                for attribute in ["orders", "mu_class", "limit", "repeat_orders", "mu_values"] {
                    let value = attributes.iter().find(|view| view.attribute == attribute).and_then(|view| view.value.as_ref());
                    let _ = crabsim_window::attributes::Form::for_attribute(attribute, value, &[], &names).value();
                }
            }
            if let Some(time) = workspace.attributes(&object.name).ok().and_then(|all| all.into_iter().find(|view| view.attribute == "process_time")) {
                crabsim_window::attributes::Form::for_attribute("process_time", time.value.as_ref(), &[], &workspace.names_of_instance(&object.name));
            }
        }
    }
    assert!(flawed > 300, "most of them have problems: {flawed}");
}
