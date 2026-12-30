//! What a person does with libraries that lie in a folder shared with others (spec issue 478, F10).
//! Ben is someone else with that folder, on another computer.

use super::files::Outside;
use super::*;
use std::path::Path;

const LINE: &str = r#"{ "format_version": 5, "libraries": { "conveyors": 1 },
    "instances": [
        { "name": "In", "class": "Source", "stream": 0, "position": { "x": 5, "y": 5 }, "attributes": { "interval": "00:00:20" } },
        { "name": "Work", "class": "conveyors/Belt", "stream": 1, "position": { "x": 10, "y": 5 } },
        { "name": "Out", "class": "Drain", "stream": 2, "position": { "x": 15, "y": 5 } }
    ],
    "connections": [{ "from": "In", "to": "Work", "exit": 1, "entrance": 1 }, { "from": "Work", "to": "Out", "exit": 1, "entrance": 1 }]
}"#;

fn install(home: &Path, library: &str, version: u32) {
    let folder = home.join(format!("libraries/{library}/v{version}"));
    std::fs::create_dir_all(&folder).unwrap();
    let text = json!({ "format_version": 1, "name": library, "version": version, "description": format!("The {library} of our plant"),
        "classes": [{ "name": "Belt", "parent": "Station", "attributes": { "process_time": format!("00:00:0{version}") } }] });
    std::fs::write(folder.join("library.json"), text.to_string()).unwrap();
}

struct Ben {
    home: PathBuf,
    catalogue: Catalogue,
}

impl Ben {
    fn puts(&self, library: &str, version: u32) {
        install(&self.home, library, version);
        self.catalogue.call("put_in_library_folder", json!({ "library": library })).unwrap();
    }

    fn locks(&self, locked: bool) {
        self.catalogue.call("lock_library", json!({ "library": "conveyors", "locked": locked })).unwrap();
    }
}

impl Stage {
    /// The window on a crabsim file whose model uses conveyors 1, which lies in the folder shared
    /// with Ben, after `before` was done to it.
    fn with_ben(name: &str, before: impl FnOnce(&Ben)) -> (Stage, Outside, Ben) {
        let (mut stage, outside) = Stage::start(name);
        install(&stage.folder.join("home"), "conveyors", 1);
        let (home, project, shared) = (stage.folder.join("ben-home"), stage.folder.join("ben"), stage.shared());
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        install(&home, "conveyors", 1);
        let mut settings = for_tests::settings(&project, Source::Cli);
        settings.home = Some(home.clone());
        let ben = Ben { home, catalogue: Catalogue::open(settings).unwrap() };
        ben.catalogue.call("add_library_folder", json!({ "folder": shared })).unwrap();
        ben.puts("conveyors", 1);
        before(&ben);
        let file = stage.make("Line.crabsim", &[("line.json", LINE)]);
        stage.cli(&file).call("add_library_folder", json!({ "folder": shared })).unwrap();
        stage.pick_and_open(&outside, &file);
        stage.looked();
        (stage, outside, ben)
    }

    fn shared(&self) -> PathBuf {
        self.folder.join("shared")
    }

    /// Frames until the folders were looked at.
    fn looked(&mut self) {
        self.rest();
        self.until("the look into the folders", |stage| {
            let folders = &stage.ui.library_folders;
            folders.checking_for().is_none() && folders.looking_for().is_none() && !stage.ui.tree.newest_reading && !stage.ui.files.busy() && !stage.ui.workspace.saving()
        });
        self.settle();
    }

    fn uses(&self) -> Value {
        let read = self.ui.workspace.catalogue().unwrap().call("read_model", json!({ "path": "line.json" })).unwrap();
        serde_json::from_str::<Value>(read["text"].as_str().unwrap()).unwrap()["libraries"].clone()
    }

    fn right_click(&mut self, words: &str) {
        let at = self.shown(words).unwrap_or_else(|| panic!("nothing says {words:?}, only {:?}", self.words()));
        self.move_to(at);
        self.rest();
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }], self.mouse());
        }
        (0..3).for_each(|_| self.rest());
    }

    fn libraries_panel(&mut self) {
        show_place(&mut self.ui, Place::Libraries);
        self.settle();
        self.until("the newest versions", |stage| !stage.ui.tree.newest_reading);
        self.rest();
    }

    fn settings_panel(&mut self) {
        show_place(&mut self.ui, Place::Settings);
        self.settle();
    }

    /// Changes the belt in the model's own draft of conveyors.
    fn drafts(&mut self) {
        save_change(&mut self.ui, "A draft", false, |workspace| workspace.set_class_attribute("conveyors/Belt", "process_time", json!("00:00:07"), false), |_, done| done.unwrap());
        self.settle();
        assert!(self.ui.workspace.drafts().contains("conveyors"));
    }

    fn in_shared(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.shared()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

#[test]
fn a_newer_version_in_the_folder_is_offered_and_taken() {
    let (mut stage, _, _) = Stage::with_ben("offered", |ben| ben.puts("conveyors", 2));
    assert!(stage.says("conveyors v2 is out, and this model uses v1."), "{:?}", stage.words());
    assert_eq!(stage.uses(), json!({ "conveyors": 1 }), "nothing changes by itself");
    stage.click("Upgrade\u{2026}");
    assert!(stage.says("Upgrade conveyors from v1 to v2?"), "{:?}", stage.words());
    stage.key(Pressed::Enter, "");
    stage.looked();
    assert_eq!(stage.uses(), json!({ "conveyors": 2 }));
    assert!(!stage.says("is out"), "{:?}", stage.words());
}

#[test]
fn a_version_skipped_isnt_offered_again_until_the_user_says_so() {
    let (mut stage, _, ben) = Stage::with_ben("skipped", |ben| ben.puts("conveyors", 2));
    stage.libraries_panel();
    assert!(stage.says("Upgrade to v2"));
    stage.click("Skip this version");
    stage.settle();
    assert!(!stage.says("is out") && !stage.says("Upgrade to v2"), "{:?}", stage.words());

    let (mut stage, outside) = stage.again();
    let line = stage.line();
    stage.pick_and_open(&outside, &line);
    stage.looked();
    assert!(!stage.says("is out"), "the file keeps the choice: {:?}", stage.words());
    stage.libraries_panel();
    stage.right_click("conveyors");
    stage.click("Offer v2 again");
    stage.settle();
    assert!(stage.says("conveyors v2 is out"), "{:?}", stage.words());
    stage.click("Skip this version");
    stage.settle();

    // The one after it is offered, once the user has crabsim look.
    ben.puts("conveyors", 3);
    stage.click("Look for newer versions");
    stage.looked();
    assert!(stage.says("conveyors v3 is out, and this model uses v1."), "{:?}", stage.words());
}

#[test]
fn not_now_leaves_the_newer_version_in_the_libraries_panel() {
    let (mut stage, _, _) = Stage::with_ben("not-now", |ben| ben.puts("conveyors", 2));
    stage.click("Not now");
    assert!(!stage.says("is out"));
    stage.libraries_panel();
    assert!(stage.says("Upgrade to v2"), "{:?}", stage.words());
}

#[test]
fn a_run_in_progress_keeps_the_upgrade_waiting() {
    let (mut stage, _, _) = Stage::with_ben("running", |ben| ben.puts("conveyors", 2));
    stage.click("Start");
    stage.until("the run", |stage| stage.ui.view.run_in_progress());
    stage.settle();
    stage.click("Upgrade\u{2026}");
    assert!(!stage.says("Upgrade conveyors from"), "{:?}", stage.words());
}

#[test]
fn library_folders_are_added_and_taken_off_in_settings() {
    let (mut stage, outside) = Stage::start("folders");
    install(&stage.folder.join("home"), "conveyors", 1);
    let file = stage.make("Line.crabsim", &[("line.json", LINE)]);
    stage.pick_and_open(&outside, &file);
    let team = stage.folder.join("team");
    std::fs::create_dir_all(&team).unwrap();
    stage.settings_panel();
    assert!(stage.says("Library folders"));
    outside.pick(&team);
    stage.click("Add a folder\u{2026}");
    stage.looked();
    let shown = team.to_string_lossy().into_owned();
    assert!(stage.says("is a library folder now") && stage.ui.library_folders.names() == [shown.clone()], "{:?}", stage.words());

    // Once more, it says so, and another can be chosen.
    outside.pick(&team);
    stage.click("Add a folder\u{2026}");
    stage.looked();
    assert!(stage.says("is a library folder already"), "{:?}", stage.words());
    stage.click("Cancel");

    // Gone, it is noted in the panel and in Settings, and no message comes up.
    std::fs::remove_dir(&team).unwrap();
    stage.libraries_panel();
    stage.click("Look for newer versions");
    stage.looked();
    assert!(stage.says("can't be reached"), "{:?}", stage.words());
    assert!(stage.ui.build_error.is_none() && !a_dialog_is_open(&stage.ctx, &stage.ui));
    stage.settings_panel();
    assert!(stage.says("It can't be reached"), "{:?}", stage.words());

    stage.click("\u{d7}");
    stage.looked();
    assert!(stage.ui.library_folders.names().is_empty() && !stage.says("can't be reached"), "{:?}", stage.words());
}

#[test]
fn a_library_is_put_in_a_folder_and_its_next_version_goes_there_too() {
    let (mut stage, outside) = Stage::start("put");
    install(&stage.folder.join("home"), "conveyors", 1);
    std::fs::create_dir_all(stage.shared()).unwrap();
    let file = stage.make("Line.crabsim", &[("line.json", LINE)]);
    stage.pick_and_open(&outside, &file);
    stage.looked();
    stage.libraries_panel();
    // There is no folder yet, so it is asked for on the way.
    stage.right_click("conveyors");
    stage.click("Put in a library folder\u{2026}");
    assert!(stage.says("There is none on this computer yet"), "{:?}", stage.words());
    outside.pick(stage.shared());
    stage.click("Add a folder\u{2026}");
    stage.looked();
    stage.click("Put it there");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib"]);
    assert!(stage.says("conveyors v1 lies in"), "{:?}", stage.words());

    stage.drafts();
    stage.right_click("conveyors");
    stage.click("Publish the draft\u{2026}");
    assert!(stage.says("where everyone with that folder is offered it"), "{:?}", stage.words());
    stage.click("Publish");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors-v2.crablib"]);
    assert_eq!(stage.uses(), json!({ "conveyors": 2 }));
    assert!(stage.says("conveyors v2 is published and lies in"), "{:?}", stage.words());
}

#[test]
fn a_library_is_locked_and_unlocked_after_a_question() {
    let (mut stage, _, _) = Stage::with_ben("lock", |_| ());
    stage.libraries_panel();
    stage.right_click("conveyors");
    stage.click("Lock");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors.locked"]);
    stage.right_click("conveyors");
    stage.click("Unlock\u{2026}");
    assert!(stage.says("Unlock conveyors?") && stage.says("It is locked by"), "{:?}", stage.words());
    stage.click("Cancel");
    assert_eq!(stage.in_shared().len(), 2);
    stage.right_click("conveyors");
    stage.click("Unlock\u{2026}");
    stage.key(Pressed::Enter, "");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib"]);
}

#[test]
fn a_draft_of_a_locked_library_is_published_as_ones_own() {
    let (mut stage, _, ben) = Stage::with_ben("own", |_| ());
    stage.libraries_panel();
    stage.drafts();
    // Locked since crabsim last looked, so only publishing tells.
    ben.locks(true);
    stage.right_click("conveyors");
    stage.click("Publish the draft\u{2026}");
    stage.click("Publish");
    stage.looked();
    assert!(stage.says("conveyors is locked") && stage.says("my_conveyors"), "{:?}", stage.words());
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors.locked"], "nothing was published");

    stage.change("my_conveyors", "conveyors");
    assert!(stage.says("There is a library called conveyors already"), "{:?}", stage.words());
    stage.change("conveyors", "plant_belts");
    stage.click("Publish as my own library");
    stage.looked();
    assert_eq!(stage.uses(), json!({ "plant_belts": 1 }), "{:?}", stage.words());
    assert!(stage.says("plant_belts v1 is published, and this model uses it in place of conveyors"), "{:?}", stage.words());
    assert!(stage.ui.workspace.drafts().is_empty());
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors.locked"]);
}

#[test]
fn a_locked_library_is_unlocked_on_the_way_to_publishing() {
    let (mut stage, _, _) = Stage::with_ben("unlock-publish", |ben| ben.locks(true));
    stage.libraries_panel();
    stage.drafts();
    stage.right_click("conveyors");
    stage.click("Publish the draft\u{2026}");
    // Known already, so it doesn't first ask for what can't be.
    assert!(stage.says("conveyors is locked"), "{:?}", stage.words());
    stage.click("Unlock\u{2026}");
    stage.key(Pressed::Enter, "");
    stage.looked();
    assert!(stage.says("Publish conveyors as v2?"), "{:?}", stage.words());
    stage.click("Publish");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors-v2.crablib"]);
}

#[test]
fn a_request_to_publish_a_locked_library_is_accepted_as_ones_own() {
    let (mut stage, _, _) = Stage::with_ben("request", |ben| ben.locks(true));
    stage.drafts();
    save_change(&mut stage.ui, "A request", false, |workspace| workspace.catalogue().unwrap().call("add_request", json!({ "path": "line.json", "id": "r1", "words": "Faster belts for everyone", "publish": { "library": "conveyors" } })), |_, done| drop(done.unwrap()));
    stage.looked();
    let action = StatusAction::Answer { request: "r1".to_string(), answer: "accept", comment: None, with: AcceptedWith::default() };
    status_act(&mut stage.ui, action, true, false);
    stage.looked();
    assert!(stage.says("conveyors is locked"), "{:?}", stage.words());
    stage.click("Publish as my own library");
    stage.looked();
    assert_eq!(stage.uses(), json!({ "my_conveyors": 1 }), "{:?}", stage.words());
}

#[test]
fn a_version_published_meanwhile_is_told_and_the_draft_becomes_the_next() {
    let (mut stage, _, ben) = Stage::with_ben("meanwhile", |_| ());
    stage.libraries_panel();
    stage.drafts();
    stage.right_click("conveyors");
    stage.click("Publish the draft\u{2026}");
    assert!(stage.says("Publish conveyors as v2?"));
    ben.puts("conveyors", 2);
    stage.click("Publish");
    stage.looked();
    assert!(stage.says("Publish conveyors as v3?") && stage.says("Someone else published conveyors v2 meanwhile"), "{:?}", stage.words());
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors-v2.crablib"]);
    stage.click("Publish");
    stage.looked();
    assert_eq!(stage.in_shared(), ["conveyors-v1.crablib", "conveyors-v2.crablib", "conveyors-v3.crablib"]);
    assert_eq!(stage.uses(), json!({ "conveyors": 3 }));
}

#[test]
fn a_library_only_the_folder_has_is_added_to_the_model() {
    let (mut stage, _, _) = Stage::with_ben("fetch", |ben| ben.puts("robots", 1));
    stage.libraries_panel();
    stage.click("Add library\u{2026}");
    stage.looked();
    assert!(stage.says("The robots of our plant") && stage.says("1 more library here is installed already."), "{:?}", stage.words());
    stage.click("Add to this model");
    stage.looked();
    assert_eq!(stage.uses(), json!({ "conveyors": 1, "robots": 1 }), "{:?}", stage.words());
}

#[test]
fn another_library_of_the_same_name_is_told_apart() {
    let (mut stage, _, _) = Stage::with_ben("another", |_| ());
    // The folder's conveyors is another one now, with an id of its own.
    for name in stage.in_shared() {
        std::fs::remove_file(stage.shared().join(name)).unwrap();
    }
    let give = |home: &Path, id: &str| {
        let file = home.join("libraries/conveyors/v1/library.json");
        let mut text: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        text["id"] = json!(id);
        text["description"] = json!(id);
        std::fs::write(&file, text.to_string()).unwrap();
    };
    let other = stage.folder.join("other-home");
    install(&other, "conveyors", 1);
    give(&stage.folder.join("home"), &"a".repeat(32));
    give(&other, &"b".repeat(32));
    let mut settings = for_tests::settings(stage.folder.join("ben"), Source::Cli);
    settings.home = Some(other);
    let carl = Catalogue::open(settings).unwrap();
    carl.call("add_library_folder", json!({ "folder": stage.shared() })).unwrap();
    carl.call("put_in_library_folder", json!({ "library": "conveyors" })).unwrap();
    stage.libraries_panel();
    stage.click("Look for newer versions");
    stage.looked();
    assert!(stage.says("library called conveyors lies in"), "{:?}", stage.words());
}

/// A folder on a drive that doesn't answer holds nothing up, on a large model with many libraries
/// installed too: looking goes on behind the window, and closing the file doesn't wait for it.
#[cfg(unix)]
#[test]
fn a_folder_that_doesnt_answer_holds_nothing_up() {
    let (mut stage, outside) = Stage::start("no-answer");
    let home = stage.folder.join("home");
    install(&home, "conveyors", 1);
    (1..=40).for_each(|number| (1..=5).for_each(|version| install(&home, &format!("plant_{number}"), version)));
    let shared = stage.shared();
    std::fs::create_dir_all(&shared).unwrap();
    // Reading a pipe nobody writes to never ends, as reading a drive that is gone.
    assert!(std::process::Command::new("mkfifo").arg(shared.join("conveyors-v2.crablib")).status().unwrap().success());
    let mut large: Value = serde_json::from_str(&large()).unwrap();
    large["libraries"] = json!({ "conveyors": 1 });
    let file = stage.make("Line.crabsim", &[("large.json", &large.to_string())]);
    stage.cli(&file).call("add_library_folder", json!({ "folder": shared })).unwrap();

    let mut said = Vec::new();
    let mut timed = |stage: &mut Stage, what: &str, gesture: &dyn Fn(&mut Stage)| {
        stage.took.clear();
        gesture(stage);
        let slowest = *stage.took.iter().max().unwrap();
        said.push(format!("{what}: slowest frame {:.1} ms of {}", slowest.as_secs_f64() * 1000.0, stage.took.len()));
        assert!(slowest < LONGEST_FRAME, "a frame took longer than {LONGEST_FRAME:?}\n{}", said.join("\n"));
    };
    timed(&mut stage, "opening the file", &|stage| stage.pick_and_open(&outside, &file));
    timed(&mut stage, "the Libraries panel while the folder is looked at", &|stage| {
        stage.libraries_panel();
        std::thread::sleep(Duration::from_millis(260));
        (0..30).for_each(|_| stage.rest());
        assert!(stage.says("Looking\u{2026}"), "{:?}", stage.words());
    });
    timed(&mut stage, "an object dragged and saved", &|stage| {
        stage.zoom_to("L20 S1");
        stage.move_down("L20 S1");
    });
    timed(&mut stage, "the list of libraries", &|stage| {
        stage.click("Add library\u{2026}");
        assert!(stage.says("used by this model"), "{:?}", stage.words());
        (0..30).for_each(|_| stage.rest());
        stage.click("Close");
    });
    timed(&mut stage, "Settings", &|stage| stage.settings_panel());
    assert!(stage.ui.library_folders.checking_for().is_some(), "it still waits");
    println!("{}", said.join("\n"));
    let closing = std::time::Instant::now();
    let _ = stage.again();
    assert!(closing.elapsed() < Duration::from_secs(5), "{:?}", closing.elapsed());
}
