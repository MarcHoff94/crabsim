//! Changes saved away from the drawing thread (`Workspace::save_behind`): in order, each on the
//! model as the one before left it, none lost and none refused unsaid. No window.

use crabsim::Position;
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_window::workspace::{Came, ModelChange, Refusal, Workspace};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const DEMO: &str = include_str!("../../../models/demo.json");

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-saving-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let user = Catalogue::open(Settings::new(&folder, Source::Cli)).unwrap();
    for path in ["line.json", "other.json"] {
        user.call("write_model", json!({ "path": path, "text": DEMO })).unwrap();
    }
    folder
}

fn opened(folder: &Path) -> Workspace {
    let mut workspace = Workspace::open(folder);
    assert!(workspace.open_model("line.json"));
    workspace
}

/// What the file has, whatever the workspace says.
fn in_the_file(folder: &Path, path: &str) -> crabsim_model::Model {
    crabsim_model::load(&std::fs::read_to_string(folder.join(path)).unwrap()).unwrap()
}

type Done = Result<String, Refusal>;

fn add(workspace: &mut Workspace, x: f64) {
    workspace.save_behind("Adding a Buffer", move |workspace| {
        let done: Done = workspace.add_instance("Buffer", Position { x, y: 50.0, z: 0.0 }, false);
        Box::new(done)
    });
}

/// One frame of the window: what came of a change, taken in and drawn, and the next begun.
fn frame(workspace: &mut Workspace) -> Option<Result<Done, String>> {
    let saved = workspace.saved().map(|saved| saved.map(|answer| *answer.downcast::<Done>().unwrap()));
    if workspace.check() == Some(ModelChange::Changed) {
        workspace.apply_pending();
    }
    workspace.save_next();
    saved
}

fn frames_until_saved(workspace: &mut Workspace) -> Vec<Result<Done, String>> {
    let mut came = Vec::new();
    while workspace.saving() {
        came.extend(frame(workspace));
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    came.extend(frame(workspace));
    came
}

#[test]
fn changes_asked_for_at_once_are_saved_in_order_each_on_the_model_the_last_one_left() {
    let folder = folder("order");
    let mut workspace = opened(&folder);
    let before = workspace.model().instances.len();
    for n in 0..4 {
        add(&mut workspace, f64::from(n) * 5.0);
    }
    assert!(workspace.saving());
    let names: Vec<String> = frames_until_saved(&mut workspace).into_iter().map(|came| came.unwrap().unwrap()).collect();
    let mut different = names.clone();
    different.sort();
    different.dedup();
    assert_eq!(different.len(), 4, "each is named beside those before it: {names:?}");
    let model = in_the_file(&folder, "line.json");
    assert_eq!(model.instances.len(), before + 4);
    assert_eq!(model.instances[before..].iter().map(|instance| instance.name.clone()).collect::<Vec<_>>(), names);
    assert_eq!(workspace.model(), &model, "and the window has the file's model");
    assert_eq!(workspace.check(), None);
    // Each is a step of undo.
    workspace.undo(1, false).unwrap();
    assert_eq!(in_the_file(&folder, "line.json").instances.len(), before + 3);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn one_refused_says_why_and_the_next_still_goes() {
    let folder = folder("refused");
    let mut workspace = opened(&folder);
    let before = workspace.model().instances.len();
    workspace.save_behind("Adding nothing", |workspace| {
        let done: Done = workspace.add_instance("No such class", Position { x: 0.0, y: 0.0, z: 0.0 }, false);
        Box::new(done)
    });
    add(&mut workspace, 0.0);
    let came = frames_until_saved(&mut workspace);
    let [Ok(Err(refused)), Ok(Ok(_))] = came.as_slice() else { panic!("{came:?}") };
    assert!(refused.to_string().contains("No such class"), "{refused}");
    assert_eq!(in_the_file(&folder, "line.json").instances.len(), before + 1);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_file_that_cant_be_written_is_a_refusal_too() {
    let folder = folder("unwritten");
    let mut workspace = opened(&folder);
    let file = folder.join("line.json");
    let kept = std::fs::read(&file).unwrap();
    // A folder in the file's place can't be written, whoever runs the test.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    add(&mut workspace, 0.0);
    workspace.save_next();
    workspace.finish_saving();
    let came = workspace.saved().unwrap().unwrap().downcast::<Done>().unwrap();
    assert!(came.is_err(), "{came:?}");
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, kept).unwrap();
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn closing_waits_for_every_change_and_loses_none() {
    let folder = folder("closing");
    let mut workspace = opened(&folder);
    let before = workspace.model().instances.len();
    for n in 0..3 {
        add(&mut workspace, f64::from(n) * 5.0);
    }
    workspace.save_next();
    workspace.finish_saving();
    assert_eq!(in_the_file(&folder, "line.json").instances.len(), before + 3);
    assert!(workspace.saving(), "what came of them is still to be taken");
    assert_eq!(frames_until_saved(&mut workspace).len(), 3);
    assert_eq!(workspace.model().instances.len(), before + 3);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn another_model_opens_after_what_is_being_saved_which_stays_in_its_own_file() {
    let folder = folder("another");
    let mut workspace = opened(&folder);
    let before = workspace.model().instances.len();
    add(&mut workspace, 0.0);
    workspace.save_next();
    assert!(workspace.open_model("other.json"));
    assert_eq!(in_the_file(&folder, "line.json").instances.len(), before + 1);
    assert_eq!(in_the_file(&folder, "other.json").instances.len(), before);
    assert_eq!(workspace.model().instances.len(), before);
    assert_eq!(workspace.check(), None, "the change was to the other file");
    // A change made at once waits its turn as well.
    add(&mut workspace, 0.0);
    workspace.save_next();
    workspace.add_folder("Cells", false).unwrap();
    let model = in_the_file(&folder, "other.json");
    assert_eq!((model.instances.len(), model.folders().len()), (before + 1, 1));
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn what_waits_for_the_changes_comes_after_them_and_one_put_first_before_them() {
    let folder = folder("after");
    let mut workspace = opened(&folder);
    let (go, wait) = mpsc::channel::<()>();
    let say = |word: &'static str| move |_: &mut Workspace| -> crabsim_window::saving::Answer { Box::new(word) };
    workspace.save_behind("held", move |_| {
        wait.recv().unwrap();
        Box::new("held")
    });
    workspace.save_next();
    workspace.save_behind("second", say("second"));
    workspace.after_saving(Box::new("after"));
    workspace.save_first("first", say("first"));
    assert!(workspace.saved().is_none() && workspace.being_saved(), "the window goes on meanwhile");
    workspace.save_next();
    assert!(workspace.saved().is_none(), "one at a time");
    go.send(()).unwrap();
    workspace.finish_saving();
    let came: Vec<&str> = std::iter::from_fn(|| workspace.saved()).map(|saved| *saved.unwrap().downcast::<&str>().unwrap()).collect();
    assert_eq!(came, ["held", "first", "second", "after"]);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn one_that_breaks_off_is_named_and_what_it_wrote_is_seen() {
    let folder = folder("broken");
    let mut workspace = opened(&folder);
    let before = workspace.model().instances.len();
    workspace.save_behind("Adding a Buffer", |workspace| {
        workspace.add_instance("Buffer", Position { x: 0.0, y: 50.0, z: 0.0 }, false).unwrap();
        panic!("on purpose, in a test")
    });
    add(&mut workspace, 5.0);
    let came = frames_until_saved(&mut workspace);
    let [Err(what), Ok(Ok(_))] = came.as_slice() else { panic!("{came:?}") };
    assert_eq!(what, "Adding a Buffer");
    assert_eq!(workspace.model().instances.len(), before + 2);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn what_is_read_beside_the_window_waits_for_no_change_and_is_of_the_file_as_it_was() {
    let folder = folder("read");
    let mut workspace = opened(&folder);
    let (go, wait) = mpsc::channel::<()>();
    let before = workspace.model().instances.len();
    workspace.save_behind("held", move |workspace| {
        wait.recv().unwrap();
        let done: Done = workspace.add_instance("Buffer", Position { x: 0.0, y: 50.0, z: 0.0 }, false);
        Box::new(done)
    });
    workspace.save_next();
    let count = |workspace: &mut Workspace| {
        workspace.read_behind(|workspace| Box::new(workspace.latest().instances.len()));
        workspace.wait_for_runs();
        let mut came = workspace.came();
        let Some(Came::Read(read)) = came.pop() else { panic!("{came:?}") };
        *read.downcast::<usize>().unwrap()
    };
    assert_eq!(count(&mut workspace), before);
    go.send(()).unwrap();
    frames_until_saved(&mut workspace);
    assert_eq!(count(&mut workspace), before + 1);
    let _ = std::fs::remove_dir_all(folder);
}
