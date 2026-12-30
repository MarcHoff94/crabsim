//! The Libraries panel (ADR 0040, spec issue 339, F3): the tree of the model's own classes, the
//! built-in ones and the libraries it uses, what folds, where a class dropped on a folder lands,
//! the names that tell classes apart, and the workspace opening a model that uses libraries,
//! moving classes and folders, copying a library's class in and upgrading. No window.

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_window::code_window::Listed;
use crabsim_model::{ClashAnswer, MeetingChoice};
use crabsim_window::libraries::{dropped_on, family, names_apart, rows, takes, typed_path, typed_path_in, Contents, Editing, Folds, Node, Row, RowKind, Whose};
use crabsim_window::shared_libraries::{clashes_answered, meetings_answered, ImportOutcome, Offer, RequestChoices};
use crabsim_window::status::StatusTab;
use crabsim_window::workspace::{LibrariesChanged, Refusal, Workspace};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

/// No library edited.
static NONE: BTreeSet<String> = BTreeSet::new();

/// Uses robots 1, which builds on conveyors 1, and conveyors 1 itself.
const LINE: &str = r#"{"format_version":3,"libraries":{"robots":1,"conveyors":1},"classes":[
  {"name":"Welding/Robot","parent":"robots/Cells/Robot","attributes":{"process_time":"0:50"}},
  {"name":"Press","parent":"Station"},
  {"name":"Body","parent":"MU"},
  {"name":"Station","attributes":{"process_time":"0:20"}}],
  "folders":["Spare/Later"],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"60","mu_class":"conveyors/Pallet"}},
  {"name":"Belt","class":"conveyors/Belt","position":{"x":3,"y":0}},
  {"name":"Weld","class":"Welding/Robot","position":{"x":6,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":9,"y":0}}],"connections":[
  {"from":"In","to":"Belt","exit":1,"entrance":1},
  {"from":"Belt","to":"Weld","exit":1,"entrance":1},
  {"from":"Weld","to":"Out","exit":1,"entrance":1}]}"#;

/// Version 2 moved the Belt into `Lines/`.
fn conveyors(version: u32) -> Value {
    let belt = if version == 1 { "Belt" } else { "Lines/Belt" };
    let mut file = json!({
        "format_version": 1, "name": "conveyors", "version": version, "description": "Belts and pallets",
        "classes": [
            { "name": belt, "parent": "Station", "attributes": { "process_time": "0:04" } },
            { "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }
        ]
    });
    if version == 2 {
        file["moves"] = json!([{ "from": "Belt", "to": "Lines/Belt" }]);
    }
    file
}

fn robots() -> Value {
    json!({
        "format_version": 1, "name": "robots", "version": 1, "libraries": { "conveyors": 1 },
        "classes": [
            { "name": "Cells/Robot", "parent": "Arm", "attributes": { "process_time": "0:45" } },
            { "name": "Arm", "parent": "Station", "attributes": { "capacity": 1 } }
        ]
    })
}

/// A models folder and crabsim's own folder beside it, removed afterwards.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let place = Place(std::env::temp_dir().join(format!("crabsim-ui-libraries-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&place.0);
        for library in [conveyors(1), conveyors(2), robots()] {
            let folder = place.0.join(format!("home/libraries/{}/v{}", library["name"].as_str().unwrap(), library["version"]));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("library.json"), library.to_string()).unwrap();
        }
        std::fs::create_dir_all(place.0.join("models")).unwrap();
        Catalogue::open(place.settings(Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn settings(&self, source: Source) -> Settings {
        let mut settings = Settings::new(self.0.join("models"), source);
        settings.home = Some(self.0.join("home"));
        settings
    }

    /// The window's workspace with `line.json` open.
    fn window(&self) -> Workspace {
        let mut workspace = Workspace::open_with(self.settings(Source::Ui));
        assert!(workspace.open_model("line.json"), "{:?}", workspace.take_unread());
        assert_eq!(workspace.flaws(), None);
        workspace
    }

    fn saved(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.0.join("models/line.json")).unwrap()).unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The window takes a saved file up on its next frame; here at once.
fn again(workspace: &mut Workspace) {
    assert!(workspace.open_model("line.json"), "{:?}", workspace.take_unread());
    assert_eq!(workspace.flaws(), None);
}

/// Each row as its depth in dots, its name, and what it is.
fn drawn(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let what = match &row.kind {
                RowKind::Library { version, newer, .. } => format!(" v{version}{}", newer.map_or_else(String::new, |newer| format!(" newer v{newer}"))),
                RowKind::Folder { empty, .. } => if *empty { "/ empty" } else { "/" }.to_string(),
                RowKind::Class { mu, set_here, .. } => format!("{}{}", if *mu { " MU" } else { "" }, if *set_here { " set here" } else { "" }),
                _ => String::new(),
            };
            format!("{}{}{what}", ". ".repeat(row.depth), row.name)
        })
        .collect()
}

fn module(name: &str, own: bool, version: Option<u32>, sources: &[&str]) -> Listed {
    Listed { module: name.into(), own, version, sources: sources.iter().map(|source| source.to_string()).collect(), more_sources: false, problem: None }
}

#[test]
fn the_tree_shows_the_models_own_first_then_crabsims_then_each_library_with_what_it_brings() {
    let place = Place::new("tree");
    let workspace = place.window();
    let code = [module("weigh", true, None, &["src/lib.rs"]), module("routing", false, None, &["src/lib.rs"])];
    let newest = workspace.newest_libraries();
    assert_eq!(newest, HashMap::from([("conveyors".to_string(), 2), ("robots".to_string(), 1)]));
    let contents = Contents { model: Some(workspace.model()), code: &code, newest: &newest, drafts: &NONE, opened: &NONE };
    let mut folds = Folds::default();
    // The built-in classes aren't what this checks.
    folds.toggle(&Node::BuiltIn);
    let shown = drawn(&rows(&contents, &folds));
    assert_eq!(
        shown,
        vec![
            "This model",
            ". Spare/",
            ". . Later/ empty",
            ". Welding/",
            ". . Robot",
            ". Press",
            ". Body MU",
            ". weigh",
            "crabsim",
            "robots v1",
            ". Cells/",
            ". Arm",
            "conveyors v1 newer v2",
            ". Belt",
            ". Pallet MU",
            "Shared code",
        ]
    );
    // Folders of a library and modules start folded, and unfold.
    folds.toggle(&Node::Folder("robots/Cells".into()));
    folds.toggle(&Node::Module("weigh".into(), true, None));
    folds.toggle(&Node::Model);
    folds.toggle(&Node::Model);
    let all = rows(&contents, &folds);
    let robot = all.iter().find(|row| row.path == "robots/Cells/Robot").expect("unfolded");
    assert_eq!((robot.name.as_str(), &robot.kind), ("Robot", &RowKind::Class { mu: false, whose: Whose::Library, set_here: false }));
    assert!(all.iter().any(|row| matches!(&row.kind, RowKind::File(key) if key.module == "weigh")));

    // The built-in classes once, with those the model sets values for marked, not as its own.
    let open = rows(&contents, &Folds::default());
    let stations: Vec<&Row> = open.iter().filter(|row| row.path == "Station").collect();
    assert_eq!(stations.len(), 1);
    assert_eq!(stations[0].kind, RowKind::Class { mu: false, whose: Whose::BuiltIn, set_here: true });

    // Only the model's own code is published from here, and only with its source.
    let publishes = |code: &[Listed]| -> Vec<bool> {
        let contents = Contents { model: Some(workspace.model()), code, newest: &newest, drafts: &NONE, opened: &NONE };
        let mut folds = Folds::default();
        folds.toggle(&Node::SharedCode);
        rows(&contents, &folds).iter().filter_map(|row| if let RowKind::Module { publishes, .. } = row.kind { Some(publishes) } else { None }).collect()
    };
    assert_eq!(publishes(&code), [true, false]);
    assert_eq!(publishes(&[module("weigh", true, None, &[])]), [false], "a module of which only its .wasm is there");

    // With no model open only the shared code is there.
    let nothing = Contents { model: None, code: &code, newest: &newest, drafts: &NONE, opened: &NONE };
    assert_eq!(drawn(&rows(&nothing, &Folds::default())), vec!["Shared code"]);
}

#[test]
fn a_library_only_another_needs_is_under_it_folded() {
    let place = Place::new("needed");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    let text = LINE.replace(r#","conveyors":1}"#, "}").replace(r#","mu_class":"conveyors/Pallet""#, "").replace("conveyors/Belt", "Press");
    user.call("write_model", json!({ "path": "line.json", "text": text, "overwrite": true })).unwrap();
    let workspace = place.window();
    let newest = workspace.newest_libraries();
    let contents = Contents { model: Some(workspace.model()), code: &[], newest: &newest, drafts: &NONE, opened: &NONE };
    let shown = rows(&contents, &Folds::default());
    let brought = shown.iter().find(|row| row.name == "conveyors").expect("listed");
    assert_eq!((brought.depth, brought.fold.clone()), (1, Some((Node::Library("conveyors".into()), false))));
    let RowKind::Library { newer, needed_by, about, .. } = &brought.kind else { panic!("a library") };
    assert_eq!((newer, needed_by.as_deref()), (&None, Some("robots")), "only what the model names itself is upgraded");
    assert!(about.contains("robots builds on it"), "{about}");
}

#[test]
fn a_class_dropped_on_a_folder_or_given_a_path_lands_there() {
    assert_eq!(dropped_on("Press", Some("Welding")).as_deref(), Some("Welding/Press"));
    assert_eq!(dropped_on("Welding/Robot", None).as_deref(), Some("Robot"));
    assert_eq!(dropped_on("Welding/Robot", Some("Welding")), None, "it is there already");
    assert_eq!(dropped_on("Welding", Some("Welding")), None, "a folder isn't dropped on itself");
    assert_eq!(dropped_on("Welding", Some("Welding/Old")), None, "nor into its own");
    assert_eq!(dropped_on("Welding", Some("Welding 2")).as_deref(), Some("Welding 2/Welding"));

    assert_eq!(typed_path(Some("Welding"), " Arm "), "Welding/Arm");
    assert_eq!(typed_path(None, "Arm"), "Arm");
    assert_eq!(typed_path(Some("Welding"), "Line/Arm"), "Line/Arm");
    assert_eq!(typed_path(Some("Welding"), "/Arm"), "Arm");
}

#[test]
fn classes_of_one_name_show_as_much_as_tells_them_apart() {
    let place = Place::new("names");
    let workspace = place.window();
    let model = workspace.model();
    assert_eq!(names_apart(model, &["conveyors/Pallet", "Body"]), vec!["Pallet", "Body"], "alone, its own name");
    assert_eq!(names_apart(model, &["Welding/Robot", "robots/Cells/Robot"]), vec!["Robot (this model)", "Robot (robots)"]);
    // The Source's menu of MU classes says them the same way.
    let names = workspace.names();
    assert_eq!(crabsim_window::pick::shown_as(&names.mu_classes, "conveyors/Pallet"), "Pallet");
}

#[test]
fn names_apart_add_the_folder_or_the_version_where_the_library_isnt_enough() {
    let text = r#"{"format_version":3,"classes":[{"name":"Welding/Robot","parent":"Station"},{"name":"Paint/Robot","parent":"Station"}],"instances":[]}"#;
    let model = crabsim_model::load(text).unwrap();
    assert_eq!(names_apart(&model, &["Welding/Robot", "Paint/Robot"]), vec!["Robot (Welding)", "Robot (Paint)"]);
}

#[test]
fn a_classs_family_is_its_parent_and_what_derives_straight_from_it() {
    let place = Place::new("family");
    let workspace = place.window();
    assert_eq!(family(workspace.model(), "robots/Cells/Robot"), (Some("robots/Arm".into()), vec!["Welding/Robot".into()]));
    // The model's values for a built-in class aren't a class deriving from it.
    let (parent, derived) = family(workspace.model(), "Station");
    assert_eq!(parent, None);
    assert_eq!(derived, vec!["robots/Arm", "conveyors/Belt", "Press"]);
}

#[test]
fn a_model_using_libraries_opens_with_the_values_its_classes_give() {
    let place = Place::new("open");
    let workspace = place.window();
    let time = |instance: &str| workspace.attributes(instance).unwrap().into_iter().find(|view| view.attribute == "process_time").unwrap().value.unwrap();
    assert_eq!(time("Belt"), workspace.class_attributes("conveyors/Belt").unwrap().into_iter().find(|view| view.attribute == "process_time").unwrap().value.unwrap());
    assert_eq!(workspace.library_words("conveyors/Belt").as_deref(), Some("conveyors v1"));
    assert_eq!(workspace.library_words("Press"), None);
}

#[test]
fn classes_and_folders_move_and_the_model_follows() {
    let place = Place::new("move");
    let mut workspace = place.window();
    workspace.add_folder("Line", false).unwrap();
    again(&mut workspace);
    assert!(workspace.model().folders().contains(&"Line".to_string()));
    assert!(matches!(workspace.add_folder("Line", false), Err(Refusal::Invalid(_))), "there already");

    // Moved out of its folder, the folder stays though it is empty now.
    workspace.move_class("Welding/Robot", "Line/Robot", false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[2].class, "Line/Robot");
    assert!(workspace.model().folders().contains(&"Welding".to_string()));

    workspace.move_folder("Line", "Spare/Line 2", false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[2].class, "Spare/Line 2/Robot");
    assert!(!workspace.model().folders().contains(&"Line".to_string()));

    assert!(workspace.remove_folder("Spare", false).is_err(), "not empty");
    workspace.remove_folder("Welding", false).unwrap();
    again(&mut workspace);
    assert!(!workspace.model().folders().contains(&"Welding".to_string()));

    // Each is one step back.
    workspace.undo(2, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[2].class, "Line/Robot");
    assert!(workspace.model().folders().contains(&"Welding".to_string()));
}

#[test]
fn a_librarys_class_is_copied_in_with_the_classes_it_derives_from() {
    let place = Place::new("copy");
    let mut workspace = place.window();
    workspace.copy_into_model("robots/Cells/Robot", false).unwrap();
    again(&mut workspace);
    let robot = workspace.model().class("Cells/Robot").expect("at its path in the library");
    assert_eq!((robot.parent.as_str(), robot.library.as_deref()), ("Arm", None));
    assert!(workspace.model().class("Arm").is_some());
    let names: Vec<String> = place.saved()["classes"].as_array().unwrap().iter().map(|class| class["name"].as_str().unwrap().to_string()).collect();
    assert!(!names.iter().any(|name| name.starts_with("robots/")), "a library's classes are never saved in the model: {names:?}");
}

#[test]
fn upgrading_follows_what_the_versions_moved_and_undo_takes_it_back() {
    // On its own, without robots, which builds on the version before.
    let place = Place::new("upgrade");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    let text = LINE.replace(r#""robots":1,"#, "").replace("robots/Cells/Robot", "Station");
    user.call("write_model", json!({ "path": "line.json", "text": text, "overwrite": true })).unwrap();
    let mut workspace = place.window();
    assert!(workspace.meetings("conveyors", 2, &BTreeMap::new()).is_empty());
    workspace.use_library("conveyors", 2, &BTreeMap::new(), false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[1].class, "conveyors/Lines/Belt");
    assert_eq!(workspace.library_words("conveyors/Pallet").as_deref(), Some("conveyors v2"));
    workspace.undo(1, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[1].class, "conveyors/Belt");
}

#[test]
fn an_upgrade_where_two_versions_meet_asks_which_to_use_first() {
    let place = Place::new("meet");
    let mut workspace = place.window();
    let before = place.saved();
    let refused = workspace.use_library("conveyors", 2, &BTreeMap::new(), false);
    let Err(Refusal::Invalid(why)) = refused else { panic!("{refused:?}") };
    assert!(why.contains("would meet"), "{why}");
    assert_eq!(place.saved(), before);

    let mut meetings = workspace.meetings("conveyors", 2, &BTreeMap::new());
    assert_eq!(meetings.len(), 1);
    assert_eq!(meetings[0].words(), "Two versions of conveyors meet: this model uses v2, robots uses v1.");
    let choices = meetings[0].choices();
    assert_eq!(choices.iter().map(|choice| choice.label.as_str()).collect::<Vec<_>>(), ["Keep both", "Use v2"], "v1 for everything would undo the upgrade");
    assert!(choices[0].means.contains("the other as conveyors@1/\u{2026}"), "{}", choices[0].means);
    assert!(choices[1].means.contains("also robots in place of v1"), "{}", choices[1].means);
    assert_eq!(meetings_answered(&meetings), None, "none is chosen for the user");

    // Kept, robots goes on with the version it was made with, beside the model's.
    meetings[0].chosen = Some(MeetingChoice::KeepAll);
    let answers = meetings_answered(&meetings).unwrap();
    assert!(workspace.meetings("conveyors", 2, &answers).is_empty());
    workspace.use_library("conveyors", 2, &answers, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.library_words("conveyors/Pallet").as_deref(), Some("conveyors v2"));
    assert!(workspace.model().class("conveyors@1/Belt").is_some());

    // Undone, and one version for everything instead.
    workspace.undo(1, false).unwrap();
    again(&mut workspace);
    let use_two = BTreeMap::from([("conveyors".to_string(), MeetingChoice::Use(2))]);
    workspace.use_library("conveyors", 2, &use_two, false).unwrap();
    again(&mut workspace);
    assert!(workspace.model().class("conveyors@1/Belt").is_none());
}

#[test]
fn installed_libraries_say_what_the_open_model_can_do_with_each_version() {
    let place = Place::new("installed");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    let bare = r#"{"format_version":3,"instances":[{"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"60"}}],"connections":[]}"#;
    user.call("write_model", json!({ "path": "bare.json", "text": bare })).unwrap();
    let mut workspace = place.window();
    let listed = workspace.installed_libraries().unwrap();
    assert_eq!(listed.iter().map(|library| (library.library.as_str(), library.versions.clone(), library.used)).collect::<Vec<_>>(), [("conveyors", vec![2, 1], Some(1)), ("robots", vec![1], Some(1))]);
    assert_eq!(listed[0].description, "Belts and pallets");
    assert_eq!((listed[0].offer(2), listed[0].offer(1)), (Offer::Upgrade(1), Offer::InUse));

    // A model using none of them is offered each, and adding one brings its classes.
    assert!(workspace.open_model("bare.json"));
    assert_eq!(workspace.installed_libraries().unwrap()[0].offer(1), Offer::Add);
    assert!(workspace.meetings("conveyors", 2, &BTreeMap::new()).is_empty());
    workspace.use_library("conveyors", 2, &BTreeMap::new(), false).unwrap();
    assert!(workspace.open_model("bare.json"));
    assert!(workspace.model().class("conveyors/Lines/Belt").is_some());
    assert_eq!(workspace.installed_libraries().unwrap()[0].offer(1), Offer::Older(2));
}

#[test]
fn a_library_goes_to_another_crabsim_and_a_clash_there_is_the_users_to_settle() {
    let place = Place::new("export");
    let workspace = place.window();
    let file = workspace.export_file("robots", 1);
    assert!(file.ends_with("robots-v1.crablib"), "{file}");
    let said = workspace.export_library("robots", 1, &file).unwrap();
    assert!(said.starts_with("robots v1 is written to ") && said.ends_with(", with conveyors v1."), "{said}");
    assert!(workspace.library_file(&file).unwrap().is_file());
    assert_eq!(workspace.crablib_files(), ["robots-v1.crablib"]);

    // Back where it came from, everything is installed already.
    let same = workspace.import_library("robots-v1.crablib", &[]).unwrap();
    assert_eq!(same, ImportOutcome::Imported("robots v1 was installed already and conveyors v1 was installed already.".into()));

    // Another crabsim has a conveyors v1 of its own.
    let other = place.0.join("home/libraries/conveyors/v1/library.json");
    std::fs::write(&other, conveyors(1).to_string().replace("0:04", "0:09")).unwrap();
    let ImportOutcome::Clashes(mut clashes) = workspace.import_library("robots-v1.crablib", &[]).unwrap() else { panic!("a clash") };
    assert_eq!((clashes.len(), clashes[0].words()), (1, "conveyors v1 is installed already, with other files.".to_string()));
    assert_eq!(clashes_answered(&clashes), None);
    let choices = clashes[0].choices();
    assert_eq!(choices.iter().map(|choice| choice.label.as_str()).collect::<Vec<_>>(), ["Keep both", "Replace", "Use the installed one"]);
    assert!(choices[0].means.contains("next free version"), "{}", choices[0].means);
    clashes[0].chosen = Some(ClashAnswer::KeepBoth);
    let ImportOutcome::Imported(said) = workspace.import_library("robots-v1.crablib", &clashes_answered(&clashes).unwrap()).unwrap() else { panic!("answered") };
    assert!(said.contains("conveyors v1 is installed as v3"), "{said}");
    assert!(std::fs::read_to_string(other).unwrap().contains("0:09"), "the installed one is untouched");

    let why = workspace.import_library("missing.crablib", &[]).unwrap_err();
    assert!(why.contains("missing.crablib"), "{why}");
}

#[test]
fn deleting_an_installed_version_says_when_the_folder_keeps_its_copy() {
    let place = Place::new("delete");
    let mut workspace = place.window();
    let unused = workspace.delete_library("conveyors", 2).unwrap();
    assert_eq!(unused, "conveyors v2 is deleted from crabsim.");
    let used = workspace.delete_library("conveyors", 1).unwrap();
    assert!(used.starts_with("conveyors v1 is deleted from crabsim. But ") && used.contains("keeps its copy"), "{used}");
    again(&mut workspace);
    assert!(workspace.model().class("conveyors/Belt").is_some(), "the model opens from the copy");
}

fn process_time(workspace: &Workspace) -> Value {
    let read = workspace.class_attributes("conveyors/Belt").unwrap();
    read.iter().find(|attribute| attribute.attribute == "process_time").unwrap().value.clone().unwrap()
}

#[test]
fn a_library_is_edited_in_this_models_draft_and_published_as_its_next_version() {
    let place = Place::new("draft");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    // Without robots, whose conveyors would meet the published version.
    let text = LINE.replace(r#""robots":1,"#, "").replace("robots/Cells/Robot", "Station");
    user.call("write_model", json!({ "path": "line.json", "text": text, "overwrite": true })).unwrap();
    let mut workspace = place.window();
    let of_conveyors = |workspace: &Workspace, opened: &BTreeSet<String>| {
        let newest = workspace.newest_libraries();
        let drafts = workspace.drafts();
        let contents = Contents { model: Some(workspace.model()), code: &[], newest: &newest, drafts: &drafts, opened };
        rows(&contents, &Folds::default())
    };
    let editing = |rows: &[Row]| rows.iter().find_map(|row| if let RowKind::Library { editing, .. } = &row.kind { Some(*editing) } else { None }).unwrap();
    assert_eq!(editing(&of_conveyors(&workspace, &NONE)), Editing::Offered);
    let opened = BTreeSet::from(["conveyors".to_string()]);
    let shown = of_conveyors(&workspace, &opened);
    assert_eq!(editing(&shown), Editing::Opened);
    let belt = shown.iter().find(|row| row.path == "conveyors/Belt").unwrap();
    assert_eq!(belt.kind, RowKind::Class { mu: false, whose: Whose::Draft, set_here: false });
    assert!(workspace.drafts().is_empty(), "opening it for editing makes nothing yet");

    // The first change makes the draft, and the window takes it up though the model file is as it
    // was.
    let before = place.saved();
    workspace.set_class_attribute("conveyors/Belt", "process_time", json!("0:07"), false).unwrap();
    let change = workspace.check();
    assert!(change.is_some(), "a change to a draft is one to the model");
    again(&mut workspace);
    assert_eq!(place.saved()["classes"], before["classes"]);
    assert_eq!(workspace.drafts(), opened);
    assert_eq!(process_time(&workspace), json!("00:00:07"));
    let shown = of_conveyors(&workspace, &NONE);
    assert_eq!(editing(&shown), Editing::Draft);

    // Its classes are organised as the model's own are, within the library.
    workspace.add_folder(&typed_path_in("conveyors", Some("conveyors"), "Fast"), false).unwrap();
    again(&mut workspace);
    let shown = of_conveyors(&workspace, &NONE);
    let library = shown.iter().find(|row| matches!(row.kind, RowKind::Library { .. })).unwrap();
    assert_eq!(takes(library, Some("conveyors")), Some(Some("conveyors")));
    assert_eq!(takes(library, None), None, "a class of the model's own stays in the model");
    workspace.move_class("conveyors/Belt", &dropped_on("conveyors/Belt", Some("conveyors/Fast")).unwrap(), false).unwrap();
    again(&mut workspace);
    assert!(workspace.model().class("conveyors/Fast/Belt").is_some());
    assert_eq!(workspace.model().instances[1].class, "conveyors/Fast/Belt", "the model follows the rename");
    let into_model = workspace.move_class("conveyors/Fast/Belt", "Belt", false);
    let Err(Refusal::Invalid(why)) = into_model else { panic!("{into_model:?}") };
    assert!(why.contains("copy it into this model"), "{why}");
    assert_eq!(typed_path_in("conveyors", Some("conveyors/Fast"), "conveyors/Slow/Belt"), "conveyors/Slow/Belt");
    assert_eq!(typed_path_in("conveyors", Some("conveyors/Fast"), "Slow/Belt"), "conveyors/Slow/Belt");

    // One undo takes the move back, in the draft and the model.
    workspace.undo(1, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[1].class, "conveyors/Belt");

    // A run of it says it ran a draft.
    let catalogue = workspace.catalogue().unwrap();
    let started = catalogue.call("start_run", json!({ "model": "line.json", "length": "1h", "quick": true })).unwrap();
    workspace.wait_for_runs();
    let run = started["run"].as_str().unwrap();
    assert_eq!(workspace.runs().unwrap().iter().find(|row| row.id == run).unwrap().drafts, "conveyors");
    assert_eq!(workspace.run_results(run, 1).unwrap().drafts, "conveyors");

    // Version 2 came out since and moved the belt. While the draft has another class there,
    // publishing is refused with why, and leaves no request waiting.
    assert_eq!((workspace.next_version("conveyors"), workspace.overtaken("conveyors")), (3, Some((1, 2))));
    workspace.move_class("conveyors/Pallet", "conveyors/Lines/Belt", false).unwrap();
    again(&mut workspace);
    let refused = workspace.publish_draft("conveyors", 3, false);
    let Err(Refusal::Invalid(why)) = refused else { panic!("{refused:?}") };
    assert!(why.contains("Lines/Belt"), "{why}");
    assert!(!why.contains("waiting"), "the window withdrew its own request: {why}");
    again(&mut workspace);
    assert_eq!(workspace.drafts(), opened);
    assert!(workspace.status().unwrap().requests.iter().all(|request| !request.awaits_user()));
    workspace.move_class("conveyors/Lines/Belt", "conveyors/Pallet", false).unwrap();
    again(&mut workspace);

    // Published, the draft is the library's next version, which the model uses instead of the
    // draft: with the draft's own values, and the belt where version 2 moved it, in the model too
    // (issue 380).
    workspace.take_libraries_changed();
    workspace.publish_draft("conveyors", 3, false).unwrap();
    let moved = vec![("conveyors/Belt".to_string(), "conveyors/Lines/Belt".to_string())];
    assert_eq!(workspace.take_libraries_changed(), LibrariesChanged { moved, renamed: Vec::new(), discarded: Vec::new(), published: Some("conveyors v3 is published, and this model uses it".into()) }, "for the class window to follow");
    assert_eq!(workspace.take_libraries_changed(), LibrariesChanged::default(), "once");
    again(&mut workspace);
    assert!(workspace.drafts().is_empty());
    assert!(workspace.status().unwrap().requests.iter().all(|request| !request.awaits_user()));
    assert_eq!(workspace.model().instances[1].class, "conveyors/Lines/Belt", "the model follows the move");
    assert_eq!(workspace.library_words("conveyors/Lines/Belt").as_deref(), Some("conveyors v3"));
    let read = workspace.class_attributes("conveyors/Lines/Belt").unwrap();
    assert_eq!(read.iter().find(|attribute| attribute.attribute == "process_time").unwrap().value, Some(json!("00:00:07")));
    assert_eq!(workspace.installed_libraries().unwrap()[0].versions, [3, 2, 1]);
}

#[test]
fn a_module_of_the_models_own_is_published_as_a_librarys_first_version_and_its_next() {
    let place = Place::new("module");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    let code = "use crabsim_guest::prelude::*;\n";
    user.call("write_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": code })).unwrap();
    let mut workspace = place.window();
    let before = place.saved();

    // The dialog begins with the module's name, and says what each name makes.
    let mut asked = workspace.module_publishing("routing");
    assert_eq!((asked.library(), asked.version()), ("routing", Ok(1)));
    asked.name = " sorting ".into();
    assert_eq!((asked.library(), asked.version()), ("sorting", Ok(1)));
    assert!(asked.becomes().unwrap().contains("a new library, sorting v1"), "{asked:?}");
    asked.name = "conveyors".into();
    assert_eq!(asked.version(), Ok(3));
    assert!(asked.becomes().unwrap().contains("so this makes its v3: the classes of v2"), "{asked:?}");
    for wrong in ["", "Sorting", "sorting line", "2nd", "crabsim"] {
        asked.name = wrong.into();
        assert!(asked.version().is_err() && asked.becomes().is_none(), "{wrong}");
    }

    // Published, it is installed for every model, and this one is as it was but for the request.
    workspace.save_behind("Publishing", |workspace| Box::new(workspace.publish_module("routing", "sorting", 1, false)));
    workspace.finish_saving();
    let Some(Ok(saved)) = workspace.saved() else { panic!("nothing was saved") };
    assert_eq!(saved.downcast_ref::<Result<(), Refusal>>(), Some(&Ok(())));
    let said = workspace.take_libraries_changed().published.unwrap();
    assert!(said.starts_with("sorting v1 is published. Add library"), "{said}");
    again(&mut workspace);
    let after = place.saved();
    assert_eq!((&after["libraries"], &after["classes"], &after["instances"]), (&before["libraries"], &before["classes"], &before["instances"]));
    assert!(workspace.status().unwrap().requests.iter().all(|request| !request.awaits_user()));
    let sorting = workspace.installed_libraries().unwrap().into_iter().find(|listed| listed.library == "sorting").unwrap();
    assert_eq!((sorting.versions.as_slice(), sorting.offer(1)), ([1].as_slice(), Offer::Add));
    assert!(place.0.join("models/code/models/line/routing/src/lib.rs").is_file(), "the model keeps its own module");

    // Published again it is the next version, after one an agent's request proposes.
    let mut asked = workspace.module_publishing("routing");
    asked.name = "sorting".into();
    assert_eq!(asked.version(), Ok(2));
    workspace.catalogue().unwrap().call("add_request", json!({ "path": "line.json", "words": "publish it", "publish": { "module": "routing", "library": "sorting" } })).unwrap();
    again(&mut workspace);
    let mut asked = workspace.module_publishing("routing");
    asked.name = "sorting".into();
    assert_eq!(asked.version(), Ok(3));
    workspace.publish_module("routing", "sorting", 3, false).unwrap();
    assert!(workspace.take_libraries_changed().published.unwrap().starts_with("sorting v3"), "the version the dialog said");

    // A module that is gone is refused with why, leaving no request of the window's waiting.
    again(&mut workspace);
    let waiting = workspace.waiting_for_user();
    let refused = workspace.publish_module("nothing", "nothing", 1, false);
    let Err(Refusal::Invalid(why)) = refused else { panic!("{refused:?}") };
    assert!(why.contains("no module `nothing`"), "{why}");
    again(&mut workspace);
    assert_eq!(workspace.waiting_for_user(), waiting);
}

#[test]
fn a_draft_is_thrown_away_unless_the_model_needs_it_and_undo_brings_it_back() {
    let place = Place::new("discard");
    let mut workspace = place.window();
    let changed = |library: &str| LibrariesChanged { moved: Vec::new(), renamed: Vec::new(), discarded: vec![library.to_string()], published: None };
    workspace.set_class_attribute("conveyors/Belt", "process_time", json!("0:07"), false).unwrap();
    again(&mut workspace);
    let before = place.saved();
    workspace.discard_draft("conveyors", false).unwrap();
    assert_eq!(workspace.take_libraries_changed(), changed("conveyors"));
    assert!(workspace.check().is_some(), "the window takes it up though the model file is as it was");
    again(&mut workspace);
    assert!(workspace.drafts().is_empty());
    assert_eq!(process_time(&workspace), json!("00:00:04"), "as version 1 has it");
    assert_eq!(place.saved(), before);

    // One undo brings the draft back, and what was changed in it.
    workspace.undo(1, false).unwrap();
    assert!(workspace.check().is_some());
    again(&mut workspace);
    assert_eq!(workspace.drafts(), BTreeSet::from(["conveyors".to_string()]));
    assert_eq!(process_time(&workspace), json!("00:00:07"));

    // A class only the draft has, which the model uses, is in the way.
    let added = json!({ "path": "line.json", "library": "conveyors", "classes": [{ "name": "Fast belt", "parent": "Belt" }] });
    workspace.catalogue().unwrap().call("add_classes", added).unwrap();
    again(&mut workspace);
    workspace.set_class("Belt", "conveyors/Fast belt", false).unwrap();
    again(&mut workspace);
    let refused = workspace.discard_draft("conveyors", false);
    let Err(Refusal::Invalid(why)) = refused else { panic!("{refused:?}") };
    println!("{why}");
    assert!(why.contains("Fast belt") && why.contains("Belt"), "{why}");
    assert_eq!(workspace.take_libraries_changed(), LibrariesChanged::default());
    assert_eq!(workspace.drafts().len(), 1);
    workspace.set_class("Belt", "conveyors/Belt", false).unwrap();
    again(&mut workspace);

    // An agent asks for it: accepted, the same follows.
    let agent = Catalogue::open(place.settings(Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "tidy up", "doing": "asking" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "reason": "not needed", "discard_library_draft": "conveyors" })).unwrap();
    workspace.answer("r1", "accept", None).unwrap();
    assert_eq!(workspace.take_libraries_changed(), changed("conveyors"));
    again(&mut workspace);
    assert!(workspace.drafts().is_empty());
}

#[test]
fn a_request_to_use_a_library_carries_choices_the_user_may_change() {
    let place = Place::new("request");
    let mut workspace = place.window();
    let agent = Catalogue::open(place.settings(Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "asking" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "reason": "faster belts", "use_library": { "library": "conveyors", "version": 2, "versions": { "conveyors": "keep" } } })).unwrap();
    let status = workspace.status().unwrap();
    let request = &status.requests[0];
    assert!(request.library.as_deref().is_some_and(|words| words.contains("conveyors")), "{:?}", request.library);
    let mut tab = StatusTab::new();
    let proposed = tab.choices_of(request).expect("versions meet");
    let RequestChoices::Meetings(meetings) = &proposed else { panic!("{proposed:?}") };
    assert_eq!(meetings[0].chosen, Some(MeetingChoice::KeepAll), "as its agent proposed");
    assert_eq!(proposed.accepted_over(&proposed), Some(Default::default()), "accepted as proposed");

    let mut mine = meetings.clone();
    mine[0].chosen = Some(MeetingChoice::Use(2));
    tab.choices.insert(request.id.clone(), RequestChoices::Meetings(mine));
    let with = tab.choices_of(request).unwrap().accepted_over(&proposed).unwrap();
    assert_eq!(with.versions, Some(BTreeMap::from([("conveyors".to_string(), MeetingChoice::Use(2))])));
    workspace.answer_with(&request.id, "accept", None, &with).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.library_words("conveyors/Pallet").as_deref(), Some("conveyors v2"));
    assert!(workspace.model().class("conveyors@1/Belt").is_none());
}

#[test]
fn the_right_to_edit_a_library_shows_with_the_claim() {
    let place = Place::new("grant");
    let mut workspace = place.window();
    let agent = Catalogue::open(place.settings(Source::Mcp)).unwrap();
    agent.call("claim_model", json!({ "path": "line.json", "goal": "faster belts", "doing": "asking" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "reason": "faster belts", "grant": "conveyors" })).unwrap();
    workspace.answer("r1", "accept", None).unwrap();
    let editors = workspace.editors().unwrap();
    let claim = editors.files[0].claim.as_ref().expect("held");
    assert_eq!(claim.granted_words().as_deref(), Some("May edit the library conveyors"));
    assert!(editors.marker("line.json").unwrap().ends_with(". May edit the library conveyors"), "{:?}", editors.marker("line.json"));
}

#[test]
fn the_user_lets_agents_list_the_installed_libraries() {
    let place = Place::new("listing");
    let workspace = place.window();
    let agents = || Catalogue::open(place.settings(Source::Mcp)).unwrap().call("list_libraries", json!({}));
    assert!(!workspace.agents_may_list());
    assert!(agents().is_err());
    workspace.let_agents_list(true).unwrap();
    assert!(workspace.agents_may_list());
    assert_eq!(agents().unwrap()["libraries"][0]["library"], "conveyors");
    workspace.let_agents_list(false).unwrap();
    assert!(!workspace.agents_may_list());
}

#[test]
fn adding_a_library_offers_either_version_where_what_it_builds_on_meets_the_models() {
    let place = Place::new("add-meets");
    let user = Catalogue::open(place.settings(Source::Cli)).unwrap();
    let text = LINE.replace(r#""robots":1,"conveyors":1"#, r#""conveyors":2"#).replace("robots/Cells/Robot", "Station").replace("conveyors/Belt", "conveyors/Lines/Belt");
    user.call("write_model", json!({ "path": "line.json", "text": text, "overwrite": true })).unwrap();
    let workspace = place.window();
    let meetings = workspace.meetings("robots", 1, &BTreeMap::new());
    assert_eq!(meetings[0].words(), "Two versions of conveyors meet: this model uses v2, robots uses v1.");
    assert_eq!(meetings[0].choices().iter().map(|choice| choice.label.as_str()).collect::<Vec<_>>(), ["Keep both", "Use v2", "Use v1"]);
}
