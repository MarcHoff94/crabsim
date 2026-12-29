//! Building a model in the window, through the workspace on a real catalogue: new and duplicated
//! model files, placing an instance from a class, connecting, moving and describing connections,
//! removing and renaming instances, and the class actions, each one change and one step of undo.
//! No window, as in the other UI tests.

use crabsim::Position;
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_window::workspace::{ClassEntry, ConnectionView, Dependents, End, Refusal, Workspace};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A Source feeding two Stations of one class, which feed a Drain, with a class derived from a
/// derived class and a Buffer class.
const LINE: &str = r#"{"format_version":2,"classes":[
  {"name":"Mill","parent":"Station","attributes":{"process_time":"0:45"}},
  {"name":"Fast mill","parent":"Mill","attributes":{"process_time":"0:30"}},
  {"name":"Store","parent":"Buffer","attributes":{"capacity":4}}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Station 1","class":"Mill","position":{"x":5,"y":2}},
  {"name":"Station 4","class":"Mill","position":{"x":5,"y":-2},"attributes":{"process_time":"0:50","description":"the old one"}},
  {"name":"Out","class":"Drain","position":{"x":10,"y":0}}],"connections":[
  {"from":"In","to":"Station 1","exit":1,"entrance":1},
  {"from":"In","to":"Station 4","exit":2,"entrance":1},
  {"from":"Station 1","to":"Out","exit":1,"entrance":1},
  {"from":"Station 4","to":"Out","exit":1,"entrance":2}]}"#;

/// A models folder holding `line.json`, saved by crabsim, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-building-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.0.join(relative)).unwrap()
    }

    /// The model file as it is now.
    fn model(&self) -> crabsim_model::Model {
        crabsim_model::load(&self.read("line.json")).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(folder: &Folder) -> Workspace {
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    workspace
}

/// Picks up the saved file as the window does with no run in progress.
fn picked_up(workspace: &mut Workspace) {
    assert!(workspace.check().is_some(), "the file changed");
    workspace.apply_pending();
}

fn names(model: &crabsim_model::Model) -> Vec<&str> {
    model.instances.iter().map(|instance| instance.name.as_str()).collect()
}

// ---------- Model files ----------

#[test]
fn a_new_model_is_a_file_saved_by_crabsim_with_its_own_station_and_opened() {
    let folder = Folder::new("new");
    let mut workspace = open(&folder);
    assert_eq!(workspace.new_model("plant/press line").unwrap(), "plant/press line.json", ".json is added");
    assert_eq!(workspace.opened(), Some("plant/press line.json"));
    assert_eq!(workspace.description().object_count(), 0);
    assert!(workspace.models().iter().any(|entry| entry.path == "plant/press line.json" && entry.problems == 0));
    assert!(!workspace.changed_outside(), "crabsim saved it, so it can be built on at once");
    workspace.add_instance("Source", Position { x: 0.0, y: 0.0, z: 0.0 }, false).unwrap();
    assert!(matches!(workspace.new_model("plant/press line.json"), Err(Refusal::Invalid(_))), "an existing file is refused");
    // Its own Station works 10 s on each MU, which a Station placed inherits, setting nothing.
    let model = crabsim_model::load(&folder.read("plant/press line.json")).unwrap();
    assert_eq!(model.class("Station").unwrap().attributes.to_json(), json!({ "process_time": "00:00:10" }));
    workspace.apply_pending();
    workspace.add_instance("Station", Position { x: 4.0, y: 0.0, z: 0.0 }, false).unwrap();
    let model = crabsim_model::load(&folder.read("plant/press line.json")).unwrap();
    assert!(model.instances.last().unwrap().attributes.is_empty());
    assert_eq!(model.resolve(1).unwrap().attributes.process_time, Some(crabsim::SimTime::from_secs(10)));
}

#[test]
fn duplicating_a_model_copies_it_under_a_new_name_and_lists_it() {
    let folder = Folder::new("duplicate");
    let mut workspace = open(&folder);
    assert_eq!(workspace.duplicate_model("line.json", "line variant").unwrap(), "line variant.json");
    assert_eq!(folder.read("line variant.json"), folder.read("line.json"));
    assert!(workspace.models().iter().any(|entry| entry.path == "line variant.json"));
    assert_eq!(workspace.opened(), Some("line.json"), "the model open stays open");
    assert!(workspace.duplicate_model("line.json", "line variant").is_err(), "a file already there is refused");
}

// ---------- Classes ----------

#[test]
fn the_classes_panel_is_a_tree_by_inheritance() {
    let folder = Folder::new("classes");
    let workspace = open(&folder);
    let tree: Vec<(String, usize, bool)> = workspace.classes().into_iter().map(|ClassEntry { name, depth, built_in, .. }| (name, depth, built_in)).collect();
    assert_eq!(
        tree,
        [
            ("Source".to_string(), 0, true),
            ("Station".to_string(), 0, true),
            ("Mill".to_string(), 1, false),
            ("Fast mill".to_string(), 2, false),
            ("Buffer".to_string(), 0, true),
            ("Store".to_string(), 1, false),
            ("Drain".to_string(), 0, true),
            ("Conveyor".to_string(), 0, true),
            ("CrossConveyor".to_string(), 0, true),
            ("IndexingTable".to_string(), 0, true),
            ("AssemblyStation".to_string(), 0, true),
            ("DisassemblyStation".to_string(), 0, true),
            ("Table".to_string(), 0, true),
            ("Order list".to_string(), 1, true),
            ("List".to_string(), 0, true),
            ("MU".to_string(), 0, true),
        ]
    );
    assert!(workspace.classes().iter().all(|entry| entry.mu == (entry.name == "MU")), "only MU is an MU class here");
    let mill = workspace.class_attributes("Fast mill").unwrap();
    let process_time = mill.iter().find(|view| view.attribute == "process_time").unwrap();
    assert_eq!(process_time.value, Some(json!("00:00:30")));
}

#[test]
fn a_class_dropped_on_the_canvas_adds_an_instance_named_after_it_with_the_next_number() {
    let folder = Folder::new("drop");
    let mut workspace = open(&folder);
    assert_eq!(workspace.next_name("Mill"), "Mill 1");
    assert_eq!(workspace.next_name("Station"), "Station 5", "after the highest, Station 4");
    let name = workspace.add_instance("Station", Position { x: 7.123, y: -3.456, z: 0.0 }, false).unwrap();
    assert_eq!(name, "Station 5");
    let model = folder.model();
    let added = model.instances.last().unwrap();
    assert_eq!((added.name.as_str(), added.class.as_str()), ("Station 5", "Station"));
    assert_eq!(added.position, Some(Position { x: 7.12, y: -3.46, z: 0.0 }), "to the centimetre");
    assert_eq!(added.stream, Some(4), "a stream of its own, one more than the highest");
    assert_eq!(added.attributes.process_time, Some(crabsim::SimTime::from_secs(10)), "a Station from the panel starts at 10 s, set on it to change at once");
    assert_eq!(added.attributes.to_json(), json!({ "process_time": "00:00:10" }), "and nothing else");
    picked_up(&mut workspace);
    assert_eq!(workspace.next_name("Station"), "Station 6");
    // A Source needs nothing set first: its interval is 0 by default.
    assert_eq!(workspace.add_instance("Source", Position { x: 0.0, y: 5.0, z: 0.0 }, false).unwrap(), "Source 1");
    // An instance of the model's own class takes everything from it.
    picked_up(&mut workspace);
    workspace.add_instance("Mill", Position { x: 3.0, y: 5.0, z: 0.0 }, false).unwrap();
    assert!(folder.model().instances.last().unwrap().attributes.is_empty());
}

// ---------- Connections ----------

#[test]
fn connecting_dragging_from_one_object_to_another_adds_the_last_exit_and_entrance() {
    let folder = Folder::new("connect");
    let mut workspace = open(&folder);
    workspace.connect("Station 1", "Station 4", false).unwrap();
    picked_up(&mut workspace);
    let view = workspace.connection("Station 1", "Station 4").unwrap();
    assert_eq!(view, ConnectionView { from: "Station 1".into(), to: "Station 4".into(), exit: 2, exits: 2, entrance: 2, entrances: 2, description: None, from_side: None, to_side: None });
    assert_eq!(view.exit_text(), "2nd of Station 1's 2 exits");
    assert_eq!(view.entrance_text(), "2nd of Station 4's 2 entrances");
}

#[test]
fn a_refused_connection_says_why_as_the_file_check_does() {
    let folder = Folder::new("refused");
    let mut workspace = open(&folder);
    let before = folder.read("line.json");
    let Err(Refusal::Invalid(why)) = workspace.connect("Out", "Station 1", false) else { panic!("a Drain can't pass MUs on") };
    assert!(why.contains("`Out` is a Drain"), "{why}");
    workspace.add_instance("Source", Position { x: 0.0, y: 5.0, z: 0.0 }, false).unwrap();
    picked_up(&mut workspace);
    let Err(Refusal::Invalid(why)) = workspace.connect("Source 1", "Out", false) else { panic!("a 0-interval Source into a Drain") };
    assert!(why.contains("create MUs forever"), "{why}");
    assert!(workspace.connect("In", "Station 1", false).is_err(), "already connected");
    assert_ne!(folder.read("line.json"), before, "only the Source was added");
}

#[test]
fn a_connection_moves_up_and_down_its_exits_and_entrances_and_takes_a_description() {
    let folder = Folder::new("move-connection");
    let mut workspace = open(&folder);
    workspace.move_connection("In", "Station 4", End::Exit, 1, false).unwrap();
    workspace.move_connection("Station 4", "Out", End::Entrance, 1, false).unwrap();
    workspace.describe_connection("Station 4", "Out", "via the lift", false).unwrap();
    picked_up(&mut workspace);
    let model = folder.model();
    assert_eq!(model.successors("In"), ["Station 4", "Station 1"]);
    assert_eq!(model.predecessors("Out"), ["Station 4", "Station 1"]);
    assert_eq!(workspace.connection("Station 4", "Out").unwrap().description.as_deref(), Some("via the lift"));
    workspace.describe_connection("Station 4", "Out", "", false).unwrap();
    assert_eq!(folder.model().connections_in("Out")[0].description, None, "an empty description removes it");
}

#[test]
fn disconnecting_removes_the_connection_and_closes_up_the_others() {
    let folder = Folder::new("disconnect");
    let mut workspace = open(&folder);
    workspace.disconnect("In", "Station 1", false).unwrap();
    let model = folder.model();
    assert_eq!(model.connections_out("In").iter().map(|c| (c.to.as_str(), c.exit)).collect::<Vec<_>>(), [("Station 4", 1)]);
}

// ---------- Instances ----------

#[test]
fn removing_an_instance_takes_its_connections_which_are_named_first() {
    let folder = Folder::new("remove");
    let mut workspace = open(&folder);
    assert_eq!(
        workspace.instance_connections("Station 1"),
        [("In".to_string(), "Station 1".to_string()), ("Station 1".to_string(), "Out".to_string())]
    );
    assert_eq!(workspace.instance_connections("Nobody"), Vec::<(String, String)>::new());
    workspace.remove_instance("Station 1", false).unwrap();
    let model = folder.model();
    assert_eq!(names(&model), ["In", "Station 4", "Out"]);
    assert_eq!(model.connections.len(), 2);
    assert_eq!(model.predecessors("Out"), ["Station 4"]);
}

#[test]
fn renaming_an_instance_renames_it_in_its_connections_and_refuses_a_name_in_use() {
    let folder = Folder::new("rename");
    let mut workspace = open(&folder);
    workspace.rename_instance("Station 4", "Old mill", false).unwrap();
    let model = folder.model();
    assert_eq!(model.successors("In"), ["Station 1", "Old mill"]);
    assert!(workspace.rename_instance("Station 1", "Out", false).is_err());
    assert!(workspace.rename_instance("Station 1", " Padded ", false).is_err(), "the file's rules on names");
}

// ---------- Class actions ----------

#[test]
fn classes_are_derived_duplicated_and_renamed_through_their_references() {
    let folder = Folder::new("class-actions");
    let mut workspace = open(&folder);
    workspace.derive_class("Station", "Lathe", false).unwrap();
    workspace.duplicate_class("Mill", "Mill copy", false).unwrap();
    workspace.rename_class("Mill", "CNC mill", false).unwrap();
    let model = folder.model();
    assert_eq!(model.class("Lathe").unwrap().parent, "Station");
    assert_eq!(model.class("Lathe").unwrap().attributes.to_json(), json!({ "process_time": "00:00:10" }), "from Station, at 10 s as a placed one starts");
    assert_eq!(model.class("Mill copy").unwrap().attributes, model.class("CNC mill").unwrap().attributes);
    assert_eq!(model.class("Fast mill").unwrap().parent, "CNC mill");
    assert_eq!(model.instances[1].class, "CNC mill");
    assert!(workspace.derive_class("Station", "Source", false).is_err(), "a built-in class's name");
}

#[test]
fn removing_a_class_lists_what_depends_on_it_then_takes_them_all_in_one_change() {
    let folder = Folder::new("remove-class");
    let mut workspace = open(&folder);
    assert_eq!(
        workspace.class_dependents("Mill"),
        Dependents { classes: vec!["Fast mill".into()], instances: vec!["Station 1".into(), "Station 4".into()] }
    );
    assert_eq!(workspace.class_dependents("Store"), Dependents::default());
    workspace.remove_class("Mill", false).unwrap();
    let model = folder.model();
    assert!(model.class("Mill").is_none() && model.class("Fast mill").is_none());
    assert_eq!(names(&model), ["In", "Out"]);
    assert!(model.connections.is_empty());
}

#[test]
fn a_class_made_from_a_tuned_instance_takes_its_values_and_the_instance_follows_it() {
    let folder = Folder::new("make-class");
    let mut workspace = open(&folder);
    workspace.make_class("Station 4", "Slow mill", false).unwrap();
    let model = folder.model();
    let class = model.class("Slow mill").unwrap();
    assert_eq!(class.parent, "Mill", "derived from the instance's class");
    assert_eq!(class.attributes.process_time, Some(crabsim::SimTime::from_secs(50)));
    assert_eq!(class.attributes.description.as_deref(), Some("the old one"));
    let instance = &model.instances[2];
    assert_eq!(instance.class, "Slow mill");
    assert!(instance.attributes.is_empty(), "its values moved to the class");
    assert_eq!(model.resolve(2).unwrap().attributes.process_time, Some(crabsim::SimTime::from_secs(50)), "and it behaves as before");

    // One change: a name in use refuses all of it.
    let before = folder.read("line.json");
    assert!(workspace.make_class("Station 1", "Fast mill", false).is_err());
    assert_eq!(folder.read("line.json"), before);
}

#[test]
fn a_classs_own_values_are_set_and_restored_and_read_as_set_here() {
    let folder = Folder::new("class-values");
    let mut workspace = open(&folder);
    workspace.set_class_attribute("Fast mill", "process_time", json!("0:20"), false).unwrap();
    workspace.restore_class_attribute("Mill", "process_time", false).unwrap();
    let model = folder.model();
    assert_eq!(model.class("Fast mill").unwrap().attributes.process_time, Some(crabsim::SimTime::from_secs(20)));
    assert_eq!(model.class("Mill").unwrap().attributes.process_time, None);
    picked_up(&mut workspace);
    let values = workspace.class_attributes("Fast mill").unwrap();
    let process_time = values.iter().find(|view| view.attribute == "process_time").unwrap();
    assert_eq!(process_time.from, crabsim_window::workspace::ValueFrom::Instance, "set on the class shown reads as set here");
}

#[test]
fn a_built_in_classs_values_are_this_models_own_and_reach_everything_built_on_it() {
    let folder = Folder::new("built-in-values");
    let mut workspace = open(&folder);
    workspace.set_class_attribute("Station", "description", json!("ours"), false).unwrap();
    picked_up(&mut workspace);
    let model = folder.model();
    assert!(model.class("Station").unwrap().refines_built_in());
    let station = workspace.class_attributes("Station").unwrap();
    let description = station.iter().find(|view| view.attribute == "description").unwrap();
    assert_eq!((description.value.clone(), description.from.clone()), (Some(json!("ours")), crabsim_window::workspace::ValueFrom::Instance));
    let mill = workspace.attributes("Station 1").unwrap();
    let description = mill.iter().find(|view| view.attribute == "description").unwrap();
    assert_eq!(description.from, crabsim_window::workspace::ValueFrom::Class("Station".into()), "a Mill inherits it");
    // The panel shows it as the built-in class, once.
    let names: Vec<String> = workspace.classes().into_iter().map(|entry| entry.name).collect();
    assert_eq!(names, ["Source", "Station", "Mill", "Fast mill", "Buffer", "Store", "Drain", "Conveyor", "CrossConveyor", "IndexingTable", "AssemblyStation", "DisassemblyStation", "Table", "Order list", "List", "MU"]);
    // Nothing depends on it in a way removing it would take: the built-in is still there.
    assert_eq!(workspace.class_dependents("Station"), Dependents::default());
    // Restoring its last value removes it.
    workspace.restore_class_attribute("Station", "description", false).unwrap();
    assert!(folder.model().class("Station").is_none());
}

#[test]
fn a_model_with_no_stations_gets_its_own_station_at_10_s_when_the_first_is_placed() {
    let folder = Folder::new("first-station");
    let mut workspace = open(&folder);
    workspace.remove_class("Mill", false).unwrap();
    picked_up(&mut workspace);
    workspace.add_instance("Station", Position { x: 4.0, y: 0.0, z: 0.0 }, false).unwrap();
    let model = folder.model();
    assert_eq!(model.class("Station").unwrap().attributes.to_json(), json!({ "process_time": "00:00:10" }));
    assert!(model.instances.last().unwrap().attributes.is_empty(), "it inherits the 10 s");
    picked_up(&mut workspace);
    workspace.derive_class("Station", "Lathe", false).unwrap();
    assert!(folder.model().class("Lathe").unwrap().attributes.is_empty(), "and so does a class derived from Station");
}

// ---------- Several at once ----------

#[test]
fn several_instances_are_removed_in_one_change_with_their_connections() {
    let folder = Folder::new("remove-several");
    let mut workspace = open(&folder);
    workspace.remove_instances(&["Station 1".to_string(), "Station 4".to_string()], false).unwrap();
    let model = folder.model();
    assert_eq!(names(&model), ["In", "Out"]);
    assert!(model.connections.is_empty());
    let before = folder.read("line.json");
    assert!(workspace.remove_instances(&["In".to_string(), "Nobody".to_string()], false).is_err());
    assert_eq!(folder.read("line.json"), before, "one change: a name not there refuses all of it");
}

#[test]
fn several_instances_move_together_in_one_change() {
    let folder = Folder::new("move-several");
    let mut workspace = open(&folder);
    let to = |x: f64, y: f64| Position { x, y, z: 0.0 };
    workspace.move_instances(&[("Station 1".to_string(), to(7.0, 3.0)), ("Station 4".to_string(), to(7.0, -1.0))], false).unwrap();
    let model = folder.model();
    assert_eq!(model.instances[1].position, Some(to(7.0, 3.0)));
    assert_eq!(model.instances[2].position, Some(to(7.0, -1.0)));
}

#[test]
fn a_value_is_set_on_several_in_one_change_and_they_can_share_a_new_class() {
    let folder = Folder::new("several-values");
    let mut workspace = open(&folder);
    let both = ["Station 1".to_string(), "Station 4".to_string()];
    workspace.set_attribute_on_all(&both, "process_time", json!("0:40"), false).unwrap();
    let model = folder.model();
    for index in [1, 2] {
        assert_eq!(model.instances[index].attributes.process_time, Some(crabsim::SimTime::from_secs(40)));
    }
    picked_up(&mut workspace);
    workspace.make_class_from_all(&both, "Paired mill", false).unwrap();
    let model = folder.model();
    let class = model.class("Paired mill").unwrap();
    assert_eq!(class.parent, "Mill", "derived from the class they share");
    assert_eq!(class.attributes.process_time, Some(crabsim::SimTime::from_secs(40)), "the values they all set alike");
    assert_eq!(class.attributes.description, None, "but not one only Station 4 sets");
    assert_eq!(model.instances[1].class, "Paired mill");
    assert!(model.instances[1].attributes.is_empty());
    assert_eq!(model.instances[2].attributes.description.as_deref(), Some("the old one"), "what differs stays on the instance");
    picked_up(&mut workspace);
    let Err(Refusal::Invalid(why)) = workspace.make_class_from_all(&["In".to_string(), "Station 1".to_string()], "Mixed", false) else {
        panic!("instances of different classes")
    };
    assert!(why.contains("one class"), "{why}");
}

#[test]
fn a_command_line_is_one_batch_placing_beside_the_selection() {
    let folder = Folder::new("command-line");
    let mut workspace = open(&folder);
    let placed = workspace.run_commands("add Mill as Drill; connect Station 1 > Drill; set Drill.proc 0:20", Some("Station 1"), (0.0, 0.0), false).unwrap();
    assert_eq!(placed, ["Drill"]);
    let model = folder.model();
    let drill = model.instances.iter().find(|instance| instance.name == "Drill").unwrap();
    assert_eq!(drill.position, Some(Position { x: 9.0, y: 2.0, z: 0.0 }), "a Station 2 m long, 2 m to the right of Station 1");
    assert_eq!(drill.attributes.process_time, Some(crabsim::SimTime::from_secs(20)));
    assert!(model.successors("Station 1").contains(&"Drill"));

    let refused = workspace.run_commands("remove Drill; remove Nobody", None, (0.0, 0.0), false).unwrap_err();
    assert!(refused.to_string().contains("2nd command (remove Nobody)"), "{refused}");
    assert!(folder.model().instances.iter().any(|instance| instance.name == "Drill"), "nothing changed");
}

// ---------- Buffers ----------

#[test]
fn a_buffer_is_placed_from_the_classes_panel_with_no_limit_and_takes_its_values() {
    let folder = Folder::new("buffer");
    let mut workspace = open(&folder);
    let name = workspace.add_instance("Buffer", Position { x: 7.0, y: 5.0, z: 0.0 }, false).unwrap();
    assert_eq!(name, "Buffer 1");
    let value = |workspace: &Workspace, instance: &str, attribute: &str| {
        let views = workspace.attributes(instance).unwrap();
        let view = views.iter().find(|view| view.attribute == attribute).unwrap_or_else(|| panic!("no {attribute}"));
        (view.value.clone(), view.from.clone())
    };
    let names: Vec<String> = workspace.attributes("Buffer 1").unwrap().into_iter().map(|view| view.attribute).collect();
    assert_eq!(names, ["failures", "starting_mus", "capacity", "dwelling_time", "exit_strategy", "histogram_bar_width", "stop_freezes_dwelling", "dimensions", "description", "state_notes", "distribution", "on_entry", "on_exit", "on_change"]);
    assert_eq!(value(&workspace, "Buffer 1", "capacity"), (Some(json!("unlimited")), crabsim_window::workspace::ValueFrom::BuiltIn));
    assert_eq!(value(&workspace, "Buffer 1", "exit_strategy"), (Some(json!("first_in_first_out")), crabsim_window::workspace::ValueFrom::BuiltIn));

    // One of the model's own Buffer class takes that class's capacity.
    let shelf = workspace.add_instance("Store", Position { x: 7.0, y: 8.0, z: 0.0 }, false).unwrap();
    assert_eq!(value(&workspace, &shelf, "capacity"), (Some(json!(4)), crabsim_window::workspace::ValueFrom::Class("Store".into())));

    // Values typed in the inspector, as its fields give them.
    for (attribute, typed) in [("capacity", "-1"), ("dwelling_time", "0:30"), ("exit_strategy", "last_in_first_out")] {
        let mut form = crabsim_window::attributes::Form::new(attribute, None);
        form.parts[0].text = typed.to_string();
        workspace.set_attribute(&shelf, attribute, form.value().unwrap(), false).unwrap();
    }
    assert_eq!(value(&workspace, &shelf, "capacity"), (Some(json!("unlimited")), crabsim_window::workspace::ValueFrom::Instance));
    assert_eq!(value(&workspace, &shelf, "dwelling_time").0, Some(json!("00:00:30")));
    assert_eq!(value(&workspace, &shelf, "exit_strategy").0, Some(json!("last_in_first_out")));
    // It can be connected and the model still runs.
    workspace.connect("Station 1", &shelf, false).unwrap();
    workspace.connect(&shelf, "Out", false).unwrap();
    assert_eq!(workspace.flaws(), None, "the model has no problems");
}

// ---------- MU classes (ADR 0021) ----------

#[test]
fn mu_classes_are_a_tree_of_their_own_chosen_for_a_source_and_never_placed() {
    let folder = Folder::new("mu-classes");
    let mut workspace = open(&folder);

    workspace.derive_class("MU", "Tote", false).unwrap();
    picked_up(&mut workspace);
    let tree: Vec<(String, usize, bool)> = workspace.classes().into_iter().filter(|entry| entry.mu).map(|entry| (entry.name, entry.depth, entry.built_in)).collect();
    assert_eq!(tree, [("MU".to_string(), 0, true), ("Tote".to_string(), 1, false)]);
    assert_eq!(workspace.mu_classes(), ["MU", "Tote"]);
    let tote = workspace.class_attributes("Tote").unwrap();
    let names: Vec<&str> = tote.iter().map(|view| view.attribute.as_str()).collect();
    assert_eq!(names, ["capacity", "own_attributes", "description", "length", "width", "booking_point", "work_plan", "on_change"]);

    let refused = workspace.add_instance("Tote", Position { x: 0.0, y: 8.0, z: 0.0 }, false).unwrap_err();
    assert!(refused.to_string().contains("`Tote` is an MU class"), "{refused}");
}
