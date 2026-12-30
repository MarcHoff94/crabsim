//! What a person does with crabsim files (spec issue 478, F8): from the start screen, with the
//! operating system's dialogs and other windows replaced by lists.

use super::*;
use crate::project_file::{Opened, Pick, PickKind, Recent};
use crabsim_catalogue::{make_file, Settings};
use std::collections::VecDeque;
use std::path::Path;

/// Those about a newer crabsim.
mod updates;

/// What the operating system would have done.
#[derive(Clone, Default)]
pub(super) struct Outside {
    /// The places chosen in the next dialogs, none for a dialog cancelled.
    picks: Arc<Mutex<VecDeque<Option<PathBuf>>>>,
    /// What the dialogs asked for.
    asked: Arc<Mutex<Vec<Pick>>>,
    /// The files opened in other windows.
    others: Arc<Mutex<Vec<PathBuf>>>,
}

impl Outside {
    pub(super) fn pick(&self, path: impl Into<PathBuf>) {
        self.picks.lock().unwrap().push_back(Some(path.into()));
    }

    fn asked(&self) -> Pick {
        self.asked.lock().unwrap().last().cloned().expect("a dialog asked for a place")
    }
}

impl Stage {
    /// The window as it starts, with no file open, in a folder of its own.
    pub(super) fn start(name: &str) -> (Stage, Outside) {
        let folder = std::env::temp_dir().join(format!("crabsim-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("documents")).unwrap();
        std::fs::create_dir_all(folder.join("home")).unwrap();
        let folder = std::fs::canonicalize(folder).unwrap();
        Stage::begin(folder)
    }

    /// The window as it starts once more, on what is in `folder`.
    fn begin(folder: PathBuf) -> (Stage, Outside) {
        let (mut ui, session) = Ui::open(Workspace::empty(), Some(folder.join("home/window.json")));
        ui.set_waker(Arc::new(|| {}));
        let outside = Outside::default();
        let (told, others) = (outside.clone(), outside.others.clone());
        ui.files.home = folder.join("home");
        ui.files.documents = Some(folder.join("documents"));
        ui.files.picker = Some(Arc::new(move |pick| {
            told.asked.lock().unwrap().push(pick.clone());
            told.picks.lock().unwrap().pop_front().expect("a place to choose")
        }));
        ui.files.another = Some(Arc::new(move |file| {
            others.lock().unwrap().push(file.to_path_buf());
            Ok(())
        }));
        let mut stage = Stage { folder, ctx: egui::Context::default(), ui, session, size: vec2(1600.0, 1000.0), at: pos2(800.0, 30.0), down: false, time: 0.0, drawn: Vec::new(), took: Vec::new() };
        stage.settle();
        (stage, outside)
    }

    /// Closes the window and opens it again on nothing, as if it was started again.
    pub(super) fn again(self) -> (Stage, Outside) {
        let kept = self.folder.with_extension("kept");
        let folder = self.folder.clone();
        let _ = std::fs::remove_dir_all(&kept);
        // The window lets go of its file before the folder is moved, and takes the folder with it.
        let Stage { ref ui, .. } = self;
        assert!(!ui.files.busy());
        let mut stage = self;
        let gone = std::mem::replace(&mut stage.ui, Ui::open(Workspace::empty(), None).0);
        drop(gone);
        std::fs::rename(&folder, &kept).unwrap();
        drop(stage);
        std::fs::rename(&kept, &folder).unwrap();
        Stage::begin(folder)
    }

    /// The window on a new crabsim file `Line.crabsim` holding `models`, opened as a person does.
    pub(super) fn on_a_file(name: &str, models: &[(&str, &str)]) -> (Stage, Outside) {
        let (mut stage, outside) = Stage::start(name);
        let file = stage.make("Line.crabsim", models);
        stage.pick_and_open(&outside, &file);
        (stage, outside)
    }

    /// Makes a crabsim file without the window.
    pub(super) fn make(&self, name: &str, models: &[(&str, &str)]) -> PathBuf {
        let file = self.folder.join(name);
        make_file(&file).unwrap();
        let cli = self.cli(&file);
        for (path, text) in models {
            cli.call("write_model", json!({ "path": path, "text": text })).unwrap();
        }
        file
    }

    pub(super) fn pick_and_open(&mut self, outside: &Outside, file: &Path) {
        outside.pick(file);
        self.click("Open\u{2026}");
        self.until("the file", |stage| stage.ui.workspace.has_project());
        self.settle();
    }

    /// The crabsim file, as the shell has it.
    pub(super) fn cli(&self, file: &Path) -> Catalogue {
        let mut settings = Settings::new(file, Source::Cli);
        settings.home = Some(self.folder.join("home"));
        Catalogue::open(settings).unwrap()
    }

    pub(super) fn line(&self) -> PathBuf {
        self.folder.join("Line.crabsim")
    }

    /// Where an instance stands in the file, as someone else reads it.
    fn x_and_y(&self, model: &str, name: &str) -> (f64, f64) {
        let read = self.ui.workspace.catalogue().unwrap().call("read_model", json!({ "path": model })).unwrap();
        let text: Value = serde_json::from_str(read["text"].as_str().unwrap()).unwrap();
        let at = &text["instances"].as_array().unwrap().iter().find(|instance| instance["name"] == name).unwrap()["position"];
        (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap())
    }

    /// Drags an object down a little, which is one change.
    pub(super) fn move_down(&mut self, object: &str) {
        let at = self.object(object);
        self.drag(at, at + vec2(0.0, 120.0));
        self.settle();
    }

    /// Clicks an entry of the File menu.
    fn file_menu(&mut self, entry: &str) {
        self.click("File");
        self.click(entry);
        self.settle();
    }

    fn ctrl(&mut self, key: Pressed) {
        let modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }], self.mouse());
        self.settle();
    }

    /// The person closes the window. Whether it closed.
    fn close_window(&mut self) -> bool {
        let mut closed = may_close(&mut self.ui, &self.session, true);
        for _ in 0..5 {
            self.settle();
            closed = closed || may_close(&mut self.ui, &self.session, false);
        }
        closed
    }

    fn title(&self) -> String {
        title(&self.ui)
    }

    /// Frames until the title is `wanted`, which is read behind the window.
    fn titled(&mut self, wanted: &str) {
        self.until(wanted, |stage| stage.title() == wanted);
        self.rest();
    }

    fn save_by_hand(&mut self) {
        self.file_menu("Save automatically");
        self.until("the setting", |stage| stage.says("Nothing is saved until you say so"));
        self.settle();
    }
}

#[test]
fn a_first_start_offers_the_demo_which_runs_and_is_listed_the_next_time() {
    let (mut stage, _) = Stage::start("demo");
    assert_eq!(stage.title(), "crabsim");
    assert!(stage.says("New to crabsim?") && !stage.says("Animate"), "{:?}", stage.words());
    stage.click("Open the demo");
    stage.until("the demo", |stage| stage.ui.workspace.opened() == Some("demo.json"));
    stage.settle();
    assert_eq!(stage.title(), "crabsim demo - crabsim");
    assert!(stage.folder.join("documents/crabsim demo.crabsim").is_file());
    stage.click("Start");
    stage.until("the run", |stage| stage.ui.view.run_in_progress());

    let (mut stage, _) = stage.again();
    assert!(stage.says("Opened before") && !stage.says("New to crabsim?"));
    stage.click("crabsim demo");
    stage.until("the demo again", |stage| stage.ui.workspace.opened() == Some("demo.json"));
}

#[test]
fn the_demo_of_an_installed_crabsim_is_a_copy_of_its_example() {
    let (mut stage, _) = Stage::start("example");
    stage.ui.files.example = Some(stage.make("example.crabsim", &[("line.json", LINE)]));
    stage.click("Open the demo");
    stage.until("the demo", |stage| stage.ui.workspace.opened() == Some("line.json"));
    stage.settle();
    assert_eq!(stage.title(), "crabsim demo - crabsim");
    assert!(stage.folder.join("documents/crabsim demo.crabsim").is_file() && stage.folder.join("example.crabsim").is_file());
}

#[test]
fn a_new_file_is_made_where_the_person_says_and_gets_a_model() {
    let (mut stage, outside) = Stage::start("new");
    // A dialog cancelled changes nothing.
    outside.picks.lock().unwrap().push_back(None);
    stage.ctrl(Pressed::N);
    assert_eq!((stage.title().as_str(), outside.asked().kind), ("crabsim", PickKind::Save));
    outside.pick(stage.folder.join("Seat line"));
    stage.click("New\u{2026}");
    stage.titled("Seat line - crabsim");
    assert!(stage.folder.join("Seat line.crabsim").is_file(), "it gets its ending");
    stage.click("New model");
    stage.write("press line");
    stage.key(Pressed::Enter, "");
    stage.until("the model", |stage| stage.ui.workspace.opened() == Some("press line.json"));
    stage.settle();
    assert!(stage.ui.view.allows_building());
}

#[test]
fn a_place_where_a_file_lies_is_refused_and_another_can_be_chosen() {
    let (mut stage, outside) = Stage::start("there");
    std::fs::write(stage.line(), "mine").unwrap();
    outside.pick(stage.line());
    stage.click("New\u{2026}");
    stage.until("the refusal", |stage| stage.says("There is a file Line.crabsim already"));
    assert_eq!(std::fs::read_to_string(stage.line()).unwrap(), "mine");
    outside.pick(stage.folder.join("Line 2.crabsim"));
    stage.rest();
    stage.click("Choose another place\u{2026}");
    stage.titled("Line 2 - crabsim");
}

#[test]
fn a_change_in_a_file_is_saved_undone_and_seen_from_outside() {
    let (mut stage, _) = Stage::on_a_file("change", &[("line.json", LINE), ("other.json", OTHER)]);
    assert_eq!(stage.ui.workspace.models().len(), 2);
    stage.click("line.json");
    stage.settle();
    let before = stage.x_and_y("line.json", "Press");
    stage.move_down("Press");
    let after = stage.x_and_y("line.json", "Press");
    assert!(after.1 < before.1, "{before:?} {after:?}");
    stage.key(Pressed::U, "u");
    stage.settle();
    assert_eq!(stage.x_and_y("line.json", "Press"), before);
    // An agent changes the file while the window is open.
    let mut settings = Settings::new(stage.line(), Source::Mcp);
    settings.home = Some(stage.folder.join("home"));
    let agent = Catalogue::open(settings).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "a shorter line", "doing": "moving the press" })).unwrap();
    agent.call("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Press", "position": { "x": 10.0, "y": 2.0 } }] })).unwrap();
    stage.until("the agent's change", |stage| stage.ui.view.objects().iter().any(|object| object.name == "Press" && object.centre.y == 2.0));
    // The model open last opens with the file the next time.
    drop(agent);
    let (mut stage, _) = stage.again();
    stage.click("Line");
    stage.until("the model of before", |stage| stage.ui.workspace.opened() == Some("line.json"));
}

#[test]
fn a_second_file_opens_in_another_window() {
    let (mut stage, outside) = Stage::on_a_file("second", &[("line.json", LINE)]);
    let second = stage.make("Second.crabsim", &[("other.json", OTHER)]);
    outside.pick(&second);
    stage.file_menu("Open\u{2026}");
    assert_eq!(*outside.others.lock().unwrap(), std::slice::from_ref(&second));
    assert_eq!(stage.title(), "Line - crabsim", "this window keeps its file");
    // The same file again stays here, and one dropped on the window opens as one chosen.
    outside.pick(stage.line());
    stage.ctrl(Pressed::O);
    assert!(stage.says("Line is open here"), "{:?}", stage.words());
    file_dropped(&mut stage.ui, &second);
    stage.settle();
    assert_eq!(outside.others.lock().unwrap().len(), 2);
}

#[test]
fn a_file_open_in_a_window_brings_that_window_to_the_front() {
    let (mut first, _) = Stage::on_a_file("front", &[("line.json", LINE)]);
    assert!(watched_files(&first.ui).iter().any(|file| file.ends_with("come-forward")), "an idle window is woken for it");
    let Opened::InAnotherWindow = crate::project_file::open(&first.line(), None, &first.ui.files.home) else { panic!("it is open") };
    first.rest();
    assert!(std::mem::take(&mut first.ui.main_wanted));
    first.rest();
    assert!(!first.ui.main_wanted, "once");
}

#[test]
fn a_file_that_is_gone_says_so_and_goes_off_the_list() {
    let (stage, _) = Stage::on_a_file("gone", &[("line.json", LINE)]);
    let (mut stage, _) = stage.again();
    std::fs::remove_file(stage.line()).unwrap();
    stage.click("Line");
    stage.until("why", |stage| stage.says("no such file"));
    stage.rest();
    stage.click("Close");
    stage.click("\u{d7}");
    assert!(!stage.says("Opened before"));
    let (stage, _) = stage.again();
    assert!(stage.says("New to crabsim?"));
}

#[test]
fn a_damaged_file_offers_its_safety_copy() {
    let (stage, _) = Stage::on_a_file("damaged", &[("line.json", LINE)]);
    let (mut stage, outside) = stage.again();
    std::fs::write(stage.line(), "cut short").unwrap();
    stage.click("Line");
    stage.until("why", |stage| stage.says("Line can't be opened"));
    stage.settle();
    outside.pick(stage.folder.join("Line rescued.crabsim"));
    stage.click("The copy from");
    stage.until("the copy", |stage| stage.ui.workspace.opened() == Some("line.json"));
    assert_eq!(outside.asked().name, "Line rescued");
    assert_eq!(stage.title(), "Line rescued - crabsim");
}

#[test]
fn saving_by_hand_marks_what_waits_until_ctrl_s() {
    let (mut stage, _) = Stage::on_a_file("by-hand", &[("line.json", LINE)]);
    stage.save_by_hand();
    assert!(!stage.says("Save"));
    let saved = stage.x_and_y("line.json", "Press");
    stage.move_down("Press");
    stage.titled("*Line - crabsim");
    assert!(stage.shown("Save").is_some());
    stage.ctrl(Pressed::S);
    stage.titled("Line - crabsim");
    assert_ne!(stage.x_and_y("line.json", "Press"), saved);
    assert!(stage.says("Saved 1 change"), "{:?}", stage.words());
    assert!(stage.close_window(), "nothing is left to ask about");
}

#[test]
fn closing_asks_about_what_was_never_saved() {
    let (mut stage, _) = Stage::on_a_file("closing", &[("line.json", LINE)]);
    stage.save_by_hand();
    let saved = stage.x_and_y("line.json", "Press");
    stage.move_down("Press");
    assert!(!stage.close_window());
    assert!(stage.says("Save Line before closing?") && stage.says("Not saved yet: 1 change."), "{:?}", stage.words());
    stage.click("Cancel");
    assert!(!may_close(&mut stage.ui, &stage.session, false), "it stays open");
    assert!(!stage.close_window());
    stage.click("Don't save");
    stage.settle();
    assert!(may_close(&mut stage.ui, &stage.session, false));
    assert_eq!(stage.x_and_y("line.json", "Press"), saved);
}

#[test]
fn saving_as_the_window_closes_keeps_the_change() {
    let (mut stage, _) = Stage::on_a_file("save-and-close", &[("line.json", LINE)]);
    stage.save_by_hand();
    stage.move_down("Press");
    let moved = stage.x_and_y("line.json", "Press");
    assert!(!stage.close_window());
    // The question is up, and Enter answers it with what is marked, Save.
    stage.rest();
    stage.key(Pressed::Enter, "");
    stage.settle();
    assert!(may_close(&mut stage.ui, &stage.session, false));
    let (mut stage, _) = stage.again();
    stage.click("Line");
    stage.until("the file", |stage| stage.ui.workspace.has_project());
    stage.settle();
    assert!(!stage.says("never saved"));
    assert_eq!(stage.x_and_y("line.json", "Press"), moved);
}

#[test]
fn what_a_crash_left_unsaved_is_asked_about_at_the_next_opening() {
    for (name, answer) in [("keep", "Keep"), ("throw", "Throw away")] {
        let (mut stage, _) = Stage::on_a_file(&format!("crash-{name}"), &[("line.json", LINE)]);
        stage.save_by_hand();
        let saved = stage.x_and_y("line.json", "Press");
        stage.move_down("Press");
        let moved = stage.x_and_y("line.json", "Press");
        // Gone without being closed.
        let (mut stage, _) = stage.again();
        stage.click("Line");
        stage.until("the question", |stage| stage.says("Keep what was never saved?"));
        stage.rest();
        stage.click(answer);
        stage.settle();
        stage.titled("Line - crabsim");
        assert_eq!(stage.x_and_y("line.json", "Press"), if name == "keep" { moved } else { saved });
        let drawn = stage.ui.view.objects().iter().find(|object| object.name == "Press").unwrap().centre;
        assert!((drawn.y - stage.x_and_y("line.json", "Press").1).abs() < 1.0, "the canvas shows it: {drawn:?}");
    }
}

#[test]
fn a_file_someone_else_has_open_is_looked_at_and_worked_on_as_a_copy() {
    let (mut stage, outside) = Stage::start("looking");
    let file = stage.make("Line.crabsim", &[("line.json", LINE)]);
    // Another user of this computer.
    let mut settings = Settings::new(&file, Source::Ui);
    settings.home = Some(stage.folder.join("another home"));
    let theirs = Catalogue::open(settings).unwrap();
    stage.pick_and_open(&outside, &file);
    assert!(stage.says("You only look at Line"), "{:?}", stage.words());
    assert_eq!(stage.title(), "Line (only looking) - crabsim");
    let before = stage.x_and_y("line.json", "Press");
    stage.move_down("Press");
    assert_eq!(stage.x_and_y("line.json", "Press"), before);
    assert!(stage.says("only open to look at"), "{:?}", stage.words());
    outside.pick(stage.folder.join("Mine"));
    stage.click("Work on a copy\u{2026}");
    stage.titled("Mine - crabsim");
    stage.settle();
    assert_eq!(stage.ui.workspace.opened(), Some("line.json"), "at the model looked at");
    stage.move_down("Press");
    assert!(stage.x_and_y("line.json", "Press").1 < before.1);
    drop(theirs);
}

/// The numbers of the runs in a file.
fn runs_in(catalogue: &Catalogue) -> Value {
    catalogue.call("query_results", json!({ "sql": "SELECT number FROM runs" })).unwrap()["rows"].clone()
}

/// Runs a file's model from the shell, `times` times, and names the runs.
fn run(cli: &Catalogue, times: usize) -> Vec<String> {
    (0..times)
        .map(|_| {
            let run = cli.call("start_run", json!({ "model": "line.json", "length": "1h" })).unwrap()["run"].as_str().unwrap().to_string();
            let until = std::time::Instant::now() + PATIENCE;
            while cli.call("run_status", json!({ "run": run })).unwrap()["state"] != "done" {
                assert!(std::time::Instant::now() < until, "{run} is still going");
                std::thread::sleep(Duration::from_millis(5));
            }
            run
        })
        .collect()
}

#[test]
fn a_copy_is_shared_with_the_results_ticked() {
    let (mut stage, outside) = Stage::on_a_file("share", &[("line.json", LINE)]);
    run(&stage.cli(&stage.line()), 2);
    stage.file_menu("Share a copy\u{2026}");
    stage.until("the list", |stage| stage.says("run-2"));
    stage.click("run-2");
    let to = stage.folder.join("For Anna.crabsim");
    outside.pick(&to);
    stage.click("Choose where it goes\u{2026}");
    stage.until("the copy", |stage| stage.says("The copy to share is written"));
    assert!(stage.says("the results of 1 run and"), "{:?}", stage.words());
    stage.click("OK");
    assert_eq!(stage.title(), "Line - crabsim");
    assert_eq!(runs_in(&stage.cli(&to)), json!([[2]]));
}

#[test]
fn a_copy_is_saved_beside_the_file_which_stays_open() {
    let (mut stage, outside) = Stage::on_a_file("copy", &[("line.json", LINE)]);
    let to = stage.folder.join("Line copy.crabsim");
    outside.pick(&to);
    stage.file_menu("Save a copy\u{2026}");
    stage.until("the copy", |stage| stage.says("The copy is written"));
    assert_eq!((outside.asked().name.as_str(), outside.asked().folder), ("Line copy", Some(stage.folder.clone())));
    assert!(to.is_file());
    assert_eq!(stage.title(), "Line - crabsim");
}

#[test]
fn old_runs_and_the_history_are_deleted_to_make_the_file_smaller() {
    let (mut stage, _) = Stage::on_a_file("smaller", &[("line.json", LINE)]);
    run(&stage.cli(&stage.line()), 2);
    stage.save_by_hand();
    stage.move_down("Press");
    stage.file_menu("Size\u{2026}");
    stage.until("the parts", |stage| stage.says("Undo history"));
    // What waits to be saved is saved first.
    stage.until("that", |stage| stage.says("Not saved yet: 1 change."));
    stage.rest();
    stage.click("Save");
    stage.until("the runs", |stage| stage.says("Delete 2 old runs") && !stage.says("Not saved yet"));
    stage.settle();
    stage.click("Delete 2 old runs");
    stage.click("Delete the undo history");
    stage.click("Delete and make smaller");
    stage.until("that it is smaller", |stage| stage.says("The file is smaller"));
    let catalogue = stage.ui.workspace.catalogue().unwrap();
    assert_eq!(runs_in(catalogue), json!([]));
}

#[test]
fn each_save_is_written_to_the_readable_folder() {
    let (mut stage, outside) = Stage::on_a_file("readable", &[("line.json", LINE)]);
    let texts = stage.folder.join("texts");
    std::fs::create_dir_all(&texts).unwrap();
    std::fs::write(texts.join("line.json"), "another").unwrap();
    stage.file_menu("Readable folder\u{2026}");
    stage.until("the setting", |stage| stage.says("It is off for this file."));
    outside.pick(&texts);
    stage.click("Choose a folder\u{2026}");
    stage.until("the question", |stage| stage.says("Write over what is there?"));
    assert_eq!(std::fs::read_to_string(texts.join("line.json")).unwrap(), "another");
    stage.rest();
    stage.click("Write over it");
    stage.until("the folder", |stage| stage.says("Each save is written to"));
    stage.rest();
    stage.click("Close");
    stage.move_down("Press");
    let y = stage.x_and_y("line.json", "Press").1;
    let written = || serde_json::from_str::<Value>(&std::fs::read_to_string(texts.join("line.json")).unwrap_or_default()).ok();
    stage.until("the change there", |_| written().is_some_and(|model| model["instances"][1]["position"]["y"] == y));
}

/// `crabsim-ui --models <folder>`, as a shortcut from before crabsim files has it.
#[test]
fn a_start_on_a_models_folder_offers_to_make_a_crabsim_file_of_it() {
    let (mut stage, outside) = Stage::start("on-a-folder");
    let models = stage.folder.join("my-models");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("line.json"), LINE).unwrap();
    stage.ui.files.begin_with = Some(models);
    stage.until("the models", |stage| stage.says("line.json"));
    let to = stage.folder.join("Line.crabsim");
    outside.pick(&to);
    stage.rest();
    stage.click("Choose where it goes\u{2026}");
    stage.until("the file", |stage| stage.says("Line is made"));
    assert!(to.is_file());

    let (mut stage, _) = Stage::start("on-no-folder");
    stage.ui.files.begin_with = Some(stage.folder.join("gone"));
    stage.until("why not", |stage| stage.says("The folder can't be read"));
}

#[test]
fn a_crabsim_file_is_made_of_a_models_folder() {
    let (mut stage, outside) = Stage::start("from-folder");
    let models = stage.folder.join("documents/crabsim-models");
    std::fs::create_dir_all(&models).unwrap();
    for (path, text) in [("line.json", LINE), ("other.json", OTHER)] {
        std::fs::write(models.join(path), text).unwrap();
    }
    std::fs::write(models.join("orders.csv"), "Product,Count\nFrame,3\n").unwrap();
    stage.ui.files.old_folder = Some(models.clone());
    stage.rest();
    stage.click("Make a crabsim file of it\u{2026}");
    stage.until("the models", |stage| stage.says("other.json"));
    stage.rest();
    stage.click("other.json");
    let to = stage.folder.join("Plant/Line.crabsim");
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    outside.pick(&to);
    stage.click("Choose where it goes\u{2026}");
    stage.until("the file", |stage| stage.says("Line is made"));
    assert_eq!(outside.asked().name, "crabsim-models");
    stage.rest();
    stage.click("Copy them beside the file");
    stage.until("the copy", |stage| stage.says("1 copied beside it."));
    assert!(to.with_file_name("orders.csv").is_file());
    stage.rest();
    stage.click("Open it");
    stage.until("the file open", |stage| stage.ui.workspace.opened() == Some("line.json"));
    assert_eq!(stage.ui.workspace.models().len(), 1);
    assert!(models.join("other.json").is_file(), "the folder stays");
}

#[test]
fn texts_for_agents_from_someone_else_are_read_and_allowed() {
    let (mut stage, outside) = Stage::start("unseen");
    let folder = stage.folder.join("theirs");
    std::fs::create_dir_all(folder.join("agent/skills/check-line")).unwrap();
    std::fs::write(folder.join("agent/skills/check-line/SKILL.md"), "---\nname: check-line\ndescription: How we check a line.\n---\nLook at the press first.\n").unwrap();
    let theirs = stage.folder.join("another home");
    std::fs::write(folder.join("line.json"), LINE).unwrap();
    let file = stage.folder.join("Theirs.crabsim");
    crabsim_catalogue::make_file_from_folder(&folder, None, &file, &theirs).unwrap();
    stage.pick_and_open(&outside, &file);
    assert!(stage.says("This file brings a text for agents"), "{:?}", stage.words());
    stage.click("Look at it\u{2026}");
    stage.settle();
    assert!(stage.says("Look at the press first.") && stage.says("How we check a line."), "{:?}", stage.words());
    stage.click("Allow");
    stage.settle();
    assert!(!stage.says("What this file brings") && !stage.says("This file brings"), "{:?}", stage.words());
    assert_eq!(stage.ui.workspace.catalogue().unwrap().texts_waiting(), 0);
}

#[test]
fn a_path_is_typed_where_there_is_no_dialog() {
    let (mut stage, _) = Stage::start("typed");
    let file = stage.make("Line.crabsim", &[("line.json", LINE)]);
    stage.ui.files.picker = None;
    stage.click("Open\u{2026}");
    stage.settle();
    let begun = stage.folder.join("documents").join("").display().to_string();
    // Without its ending, as people name a file.
    stage.change(&begun, &file.with_extension("").display().to_string());
    stage.key(Pressed::Enter, "");
    stage.until("the file", |stage| stage.ui.workspace.opened() == Some("line.json"));
}

#[test]
fn the_window_goes_on_drawing_on_a_large_file() {
    let (mut stage, _) = Stage::on_a_file("large", &[("large.json", &large())]);
    stage.save_by_hand();
    let mut slowest = Vec::new();
    let mut time = |stage: &mut Stage, what: &'static str| {
        slowest.push((what, std::mem::take(&mut stage.took).into_iter().max().unwrap_or_default()));
    };
    stage.took.clear();
    stage.zoom_to("L20 S25");
    stage.took.clear();
    stage.move_down("L20 S25");
    stage.titled("*Line - crabsim");
    time(&mut stage, "a move");
    stage.ctrl(Pressed::S);
    stage.titled("Line - crabsim");
    time(&mut stage, "Save");
    stage.file_menu("Size\u{2026}");
    stage.until("the parts", |stage| stage.says("Undo history"));
    time(&mut stage, "Size");
    stage.rest();
    stage.click("Close");
    stage.file_menu("Share a copy\u{2026}");
    stage.until("the size", |stage| stage.says("The copy takes about"));
    time(&mut stage, "Share");
    stage.click("Cancel");
    stage.took.clear();
    (0..60).for_each(|_| stage.rest());
    time(&mut stage, "nothing");
    let said: Vec<String> = slowest.iter().map(|(what, took)| format!("{what} {:.1} ms", took.as_secs_f64() * 1e3)).collect();
    println!("the slowest frame of each on 2,080 objects in a crabsim file: {}", said.join(", "));
    assert!(slowest.iter().all(|(_, took)| *took <= LONGEST_FRAME), "{said:?}");
}

#[test]
fn the_list_of_files_is_shared_by_windows() {
    let (stage, _) = Stage::on_a_file("shared-list", &[("line.json", LINE)]);
    let kept = crate::project_file::recent(&stage.folder.join("home/window.json"));
    assert_eq!(kept, [Recent { file: stage.line(), model: Some("line.json".into()) }]);
}

#[test]
fn the_search_field_stays_clear_of_what_stands_beside_it() {
    let (mut stage, _) = Stage::on_a_file("narrow", &[("a-line-with-a-name.json", LINE)]);
    stage.save_by_hand();
    stage.move_down("Press");
    let mut shown = Vec::new();
    for width in (900..=1700).step_by(20) {
        stage.size.x = width as f32;
        stage.frame(vec![], stage.mouse());
        stage.frame(vec![], stage.mouse());
        let in_the_bar = |words: &str| stage.drawn.iter().find(|(text, at)| text.starts_with(words) && at.center().y < 45.0).map(|(text, at)| (text.clone(), *at));
        let Some((words, search)) = in_the_bar("Search") else { continue };
        let play = in_the_bar("Play").expect("the scenario to play").1;
        assert!(search.right() < play.left(), "{words} at {width} pixels: {search:?}, {play:?}");
        if let Some((_, key)) = in_the_bar("Ctrl K") {
            assert!(search.right() < key.left() && key.right() < play.left(), "{words} at {width} pixels: {search:?}, {key:?}");
        }
        shown.push(words);
    }
    shown.dedup();
    assert_eq!(shown, ["Search", "Search or type a command"]);
}

#[test]
fn escape_closes_a_menu_and_nothing_else() {
    let (mut stage, _) = Stage::on_a_file("escape", &[("line.json", LINE)]);
    let press = stage.object("Press");
    stage.click_at(press);
    let selected = stage.ui.view.selected();
    assert!(selected.is_some());
    for (menu, entry) in [("line.json  \u{25be}", "Validate"), ("File", "Share a copy")] {
        stage.click(menu);
        stage.rest();
        assert!(stage.says(entry), "{menu}: {:?}", stage.words());
        stage.key(Pressed::Escape, "");
        stage.rest();
        assert!(!stage.says(entry), "{menu} is closed");
        assert_eq!(stage.ui.view.selected(), selected, "the object stays selected");
    }
    stage.key(Pressed::Escape, "");
    assert!(stage.ui.view.selected().is_none(), "with no menu open it is the canvas's key");
}
