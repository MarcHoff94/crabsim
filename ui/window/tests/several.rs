//! The values several selected objects share: what is read for which selection, away from the
//! drawing thread, and what the window has meanwhile. No window, as in the other UI tests.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::groups::Group;
use crabsim_window::several::{Question, Several};
use crabsim_window::workspace::Workspace;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-several-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let own = json!({ "crew": { "type": "Time", "default": "0:20" } });
        let model = json!({
            "format_version": 5,
            "classes": [
                { "name": "Welder", "parent": "Station", "attributes": { "own_attributes": own } },
                { "name": "Painter", "parent": "Station", "attributes": { "own_attributes": { "colour": { "type": "String", "default": "red" }, "crew": { "type": "Time", "default": "0:20" } } } }
            ],
            "instances": [
                { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 } },
                { "name": "Mill", "class": "Station", "position": { "x": 5, "y": 0 }, "attributes": { "process_time": "0:45", "capacity": 2 } },
                { "name": "Press", "class": "Station", "position": { "x": 10, "y": 0 }, "attributes": { "process_time": "0:30", "capacity": 2 } },
                { "name": "Weld", "class": "Welder", "position": { "x": 15, "y": 0 } },
                { "name": "Paint", "class": "Painter", "position": { "x": 20, "y": 0 } }
            ],
            "connections": []
        });
        let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
        Folder(path)
    }

    fn open(&self) -> Workspace {
        let mut workspace = Workspace::open_with(for_tests::settings(&self.0, Source::Ui));
        assert!(workspace.open_model("line.json"));
        assert_eq!(workspace.problem_count(), 0);
        workspace
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const IN: u32 = 0;
const MILL: u32 = 1;
const PRESS: u32 = 2;
const WELD: u32 = 3;
const PAINT: u32 = 4;

fn follow(several: &mut Several, workspace: &Workspace, selection: &[u32]) -> Option<Question> {
    several.follow(selection, |id| workspace.model().instances[id as usize].name.clone())
}

/// Selects these and takes in what is read for them.
fn select(several: &mut Several, workspace: &Workspace, selection: &[u32]) {
    let question = follow(several, workspace, selection).expect("others than before");
    let read = question.read(workspace);
    several.came(question.number, read);
}

fn value(several: &mut Several, attribute: &str) -> Option<Value> {
    several.drawn().values.unwrap().iter().find(|view| view.attribute == attribute).unwrap_or_else(|| panic!("no {attribute}")).value.clone()
}

fn has(several: &mut Several, attribute: &str) -> bool {
    several.drawn().values.unwrap().iter().any(|view| view.attribute == attribute)
}

fn type_time(several: &mut Several, text: &str) {
    several.forms.get_mut("process_time").unwrap().parts[0].text = text.to_string();
}

fn time(several: &Several) -> &str {
    &several.forms["process_time"].parts[0].text
}

#[test]
fn a_value_shows_where_all_of_them_have_the_same() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    assert!(several.drawn().values.is_none(), "nothing is read yet");
    select(&mut several, &workspace, &[MILL, PRESS]);
    assert_eq!(several.drawn().built_in, "Station");
    assert_eq!(value(&mut several, "capacity"), Some(json!(2)));
    assert_eq!(value(&mut several, "process_time"), None, "they differ");
    assert_eq!(time(&several), "");
}

#[test]
fn attributes_of_ones_own_show_where_each_of_them_has_it() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    for selection in [[WELD, PAINT], [PAINT, WELD]] {
        select(&mut several, &workspace, &selection);
        assert_eq!(value(&mut several, "crew"), Some(json!("00:00:20")), "at another place in each");
        assert!(!has(&mut several, "colour"));
    }
    select(&mut several, &workspace, &[MILL, WELD]);
    assert!(!has(&mut several, "crew") && has(&mut several, "process_time"));
}

#[test]
fn objects_of_different_built_in_classes_share_nothing() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    select(&mut several, &workspace, &[MILL, PRESS, IN]);
    assert_eq!(several.drawn().values.map(<[_]>::len), Some(0), "read, and nothing found");
}

#[test]
fn values_are_read_once_for_a_selection_and_again_when_the_model_changed() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    let mut several = Several::default();
    assert!(follow(&mut several, &workspace, &[]).is_none() && follow(&mut several, &workspace, &[MILL]).is_none(), "one has a window of its own");
    select(&mut several, &workspace, &[MILL, PRESS]);
    assert!(follow(&mut several, &workspace, &[MILL, PRESS]).is_none());

    workspace.set_attribute("Press", "process_time", json!("0:45"), false).unwrap();
    assert!(workspace.open_model("line.json"));
    several.outdate();
    let question = follow(&mut several, &workspace, &[MILL, PRESS]).unwrap();
    assert!(several.drawn().current, "the same objects' values can be typed in while they are read again");
    assert_eq!(several.waited(), None);
    type_time(&mut several, "0:50");
    several.forms.get_mut("capacity").unwrap().parts[0].text = "3".to_string();
    let read = question.read(&workspace);
    several.came(question.number, read);
    assert_eq!(several.forms["capacity"].parts[0].text, "3", "typed meanwhile and not applied");
    assert_eq!(time(&several), "00:00:45", "its own value changed");
    assert_eq!(several.unapplied.replaced("process_time"), Some("0:50"));
}

#[test]
fn others_values_keep_their_place_until_those_of_the_objects_selected_now_are_read() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    select(&mut several, &workspace, &[MILL, PRESS]);
    several.folds.open(Group::Work);
    several.folds.show_apply("capacity");
    type_time(&mut several, "0:50");
    let question = follow(&mut several, &workspace, &[MILL, PRESS, WELD]).unwrap();
    assert!(!several.drawn().current && several.drawn().values.is_some());
    assert!(several.waited().is_some());
    let read = question.read(&workspace);
    several.came(question.number, read);
    assert!(several.drawn().current);
    assert_eq!(time(&several), "", "what was typed was for the others");
    assert!(several.folds.is_open(Group::Work), "the same groups stay open");
    assert!(!several.folds.shows_apply("capacity"));
    assert_eq!(value(&mut several, "capacity"), None);
}

/// Ctrl+clicking quickly on a large model asks again before the last answer came.
#[test]
fn only_the_last_selections_values_count_and_the_reading_of_others_stops() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    let first = follow(&mut several, &workspace, &[MILL, PRESS]).unwrap();
    let read_in_time = first.read(&workspace);
    assert!(read_in_time.is_some());
    let second = follow(&mut several, &workspace, &[MILL, WELD]).unwrap();
    assert!(first.read(&workspace).is_none(), "nobody waits for it any more");
    several.came(first.number, read_in_time);
    assert!(several.drawn().values.is_none(), "not those of the objects selected now");
    let read = second.read(&workspace);
    several.came(second.number, read);
    assert!(several.drawn().current && several.drawn().values.is_some());

    // Back to objects whose values it has, before the others' came.
    type_time(&mut several, "0:50");
    let others = follow(&mut several, &workspace, &[MILL, PRESS]).unwrap();
    let back = follow(&mut several, &workspace, &[MILL, WELD]).unwrap();
    assert!(several.drawn().current);
    several.came(others.number, None);
    let read = back.read(&workspace);
    several.came(back.number, read);
    assert_eq!(time(&several), "0:50");
}

#[test]
fn another_models_objects_with_the_same_names_begin_anew() {
    let folder = Folder::new();
    let workspace = folder.open();
    let mut several = Several::default();
    select(&mut several, &workspace, &[MILL, PRESS]);
    type_time(&mut several, "0:50");
    several.outdate();
    let late = follow(&mut several, &workspace, &[MILL, PRESS]).unwrap();
    let read = late.read(&workspace);
    several.another_model();
    several.came(late.number, read);
    assert!(several.drawn().values.is_none(), "the last model's answer comes too late");
    select(&mut several, &workspace, &[MILL, PRESS]);
    assert_eq!(time(&several), "");
}

/// The way the window asks: on a thread of its own, the answer taken some frames later.
#[test]
fn the_values_are_read_behind_the_window() {
    let folder = Folder::new();
    let mut workspace = folder.open();
    let mut several = Several::default();
    let question = follow(&mut several, &workspace, &[MILL, PRESS]).unwrap();
    let number = question.number;
    workspace.read_behind(move |workspace| Box::new(question.read(workspace)));
    let read = loop {
        if let Some(crabsim_window::workspace::Came::Read(read)) = workspace.came().pop() {
            break read.downcast::<Option<crabsim_window::several::SharedValues>>().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    several.came(number, *read);
    assert_eq!(value(&mut several, "capacity"), Some(json!(2)));
}
