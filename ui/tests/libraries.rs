//! The Libraries panel (ADR 0040, spec issue 339, F3): the tree of the model's own classes, the
//! built-in ones and the libraries it uses, what folds, where a class dropped on a folder lands,
//! the names that tell classes apart, and the workspace opening a model that uses libraries,
//! moving classes and folders, copying a library's class in and upgrading. No window.

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_ui::code_window::Listed;
use crabsim_ui::libraries::{dropped_on, family, names_apart, rows, typed_path, Contents, Folds, Node, Row, RowKind, Whose};
use crabsim_ui::workspace::{Refusal, Workspace};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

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
    let contents = Contents { model: Some(workspace.model()), code: &code, newest: &newest };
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

    // With no model open only the shared code is there.
    let nothing = Contents { model: None, code: &code, newest: &newest };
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
    let contents = Contents { model: Some(workspace.model()), code: &[], newest: &newest };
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
    let pallet = names.mu_classes.iter().position(|class| class == "conveyors/Pallet").unwrap();
    assert_eq!(names.mu_class_labels[pallet], "Pallet");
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
    workspace.upgrade_library("conveyors", 2, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[1].class, "conveyors/Lines/Belt");
    assert_eq!(workspace.library_words("conveyors/Pallet").as_deref(), Some("conveyors v2"));
    workspace.undo(1, false).unwrap();
    again(&mut workspace);
    assert_eq!(workspace.model().instances[1].class, "conveyors/Belt");
}

#[test]
fn an_upgrade_where_two_versions_would_meet_is_refused_and_says_so() {
    let place = Place::new("meet");
    let mut workspace = place.window();
    let before = place.saved();
    let refused = workspace.upgrade_library("conveyors", 2, false);
    let Err(Refusal::Invalid(why)) = refused else { panic!("{refused:?}") };
    assert!(why.contains("would meet"), "{why}");
    assert_eq!(place.saved(), before);
}
