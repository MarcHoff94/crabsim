//! What the window's Libraries panel changes a model with (ADR 0040, spec issue 339, F3): folders
//! added, renamed and removed and a library's class copied in through `edit_model`, `use_library`
//! for the user alone, and `get_library`'s installed versions, which an agent isn't given.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};

const LINE: &str = r#"{"format_version":3,"libraries":{"conveyors":1},"classes":[
  {"name":"Line/Mill","parent":"Station"},{"name":"Line/Old/Mill 0","parent":"Line/Mill"}],"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10","mu_class":"conveyors/Pallet"}},
  {"name":"Work","class":"Line/Mill","position":{"x":3,"y":0}},
  {"name":"Belt","class":"conveyors/Belt","position":{"x":5,"y":0}},
  {"name":"Out","class":"Drain","position":{"x":8,"y":0}}],"connections":[
  {"from":"In","to":"Work","exit":1,"entrance":1},
  {"from":"Work","to":"Belt","exit":1,"entrance":1},
  {"from":"Belt","to":"Out","exit":1,"entrance":1}]}"#;

struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        for version in [1, 2, 10] {
            let belt = if version == 1 { "Belt" } else { "Lines/Belt" };
            let mut file = json!({ "format_version": 1, "name": "conveyors", "version": version, "classes": [
                { "name": belt, "parent": "Station" }, { "name": "Pallet", "parent": "MU" }] });
            if version == 2 {
                file["moves"] = json!([{ "from": "Belt", "to": "Lines/Belt" }]);
            }
            place.home.write(&format!("libraries/conveyors/v{version}/library.json"), &file.to_string());
        }
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }

    fn saved(&self) -> Value {
        serde_json::from_str(&self.folder.read("line.json")).unwrap()
    }
}

fn edit(catalogue: &Catalogue, changes: Value) -> Result<Value, String> {
    catalogue.call("edit_model", json!({ "path": "line.json", "changes": changes })).map_err(|error| error.to_string())
}

#[test]
fn folders_are_added_renamed_with_what_is_in_them_and_removed_when_empty() {
    let place = Place::new("window-folders");
    let user = place.open(Source::Cli);
    edit(&user, json!([{ "change": "add_folder", "folder": "Spare" }])).unwrap();
    assert_eq!(place.saved()["folders"], json!(["Spare"]));
    for (changes, why) in [
        (json!([{ "change": "add_folder", "folder": "Line" }]), "already"),
        (json!([{ "change": "add_folder", "folder": "Line//x" }]), "Line//x"),
        (json!([{ "change": "remove_folder", "folder": "Line" }]), "isn't empty"),
        (json!([{ "change": "remove_folder", "folder": "None" }]), "no folder"),
        (json!([{ "change": "rename_folder", "folder": "Line", "to": "Line/Old/In" }]), "into itself"),
        (json!([{ "change": "rename_folder", "folder": "Line", "to": "Spare" }]), "already"),
        (json!([{ "change": "rename_folder", "folder": "None", "to": "Some" }]), "no folder"),
    ] {
        let refusal = edit(&user, changes.clone()).unwrap_err();
        assert!(refusal.contains(why), "{changes}: {refusal}");
    }

    edit(&user, json!([{ "change": "rename_folder", "folder": "Line", "to": "Spare/Line" }])).unwrap();
    let saved = place.saved();
    let names: Vec<&str> = saved["classes"].as_array().unwrap().iter().map(|class| class["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Spare/Line/Mill", "Spare/Line/Old/Mill 0"]);
    assert_eq!(saved["classes"][1]["parent"], "Spare/Line/Mill");
    assert_eq!(saved["instances"][1]["class"], "Spare/Line/Mill");

    // Moving the only folder out of another leaves that one, empty.
    edit(&user, json!([{ "change": "rename_folder", "folder": "Spare/Line", "to": "Line" }])).unwrap();
    assert_eq!(place.saved()["folders"], json!(["Spare"]));
    edit(&user, json!([{ "change": "remove_folder", "folder": "Spare" }])).unwrap();
    assert!(place.saved().get("folders").is_none());
}

#[test]
fn a_librarys_class_is_copied_into_the_model_unlinked() {
    let place = Place::new("window-copy");
    let user = place.open(Source::Cli);
    edit(&user, json!([{ "change": "copy_library_class", "name": "conveyors/Belt" }])).unwrap();
    let saved = place.saved();
    let names: Vec<&str> = saved["classes"].as_array().unwrap().iter().map(|class| class["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Line/Mill", "Line/Old/Mill 0", "Belt"]);
    assert_eq!(saved["instances"][2]["class"], "conveyors/Belt", "what uses the library's class still does");
    assert!(edit(&user, json!([{ "change": "copy_library_class", "name": "Line/Mill" }])).is_err(), "the model's own already");
}

#[test]
fn agents_arent_told_of_the_windows_changes() {
    let place = Place::new("window-schema");
    let agent = place.open(Source::Mcp);
    let schema = agent.operations().find(|operation| operation.name == "edit_model").unwrap().input_schema.to_string();
    for change in ["add_folder", "remove_folder", "rename_folder", "copy_library_class"] {
        assert!(!schema.contains(change), "{change}");
    }
}

#[test]
fn the_user_upgrades_a_library_as_one_step_and_an_agent_cant() {
    let place = Place::new("window-upgrade");
    let agent = place.open(Source::Mcp);
    let refused = agent.call("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 })).unwrap_err().to_string();
    assert!(refused.contains("only for the user"), "{refused}");

    let user = place.open(Source::Cli);
    let used = user.call("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 })).unwrap();
    assert_fits_its_schema(&user, "use_library", &used);
    assert_eq!((&used["before"], &used["version"]), (&json!(1), &json!(2)));
    let saved = place.saved();
    assert_eq!(saved["libraries"], json!({ "conveyors": 2 }));
    assert_eq!(saved["instances"][2]["class"], "conveyors/Lines/Belt");
    assert!(place.folder.join("libraries/conveyors/v2/library.json").is_file());

    // Only to a later version that is installed; refused, the file stays.
    for version in [1, 2, 7] {
        let refused = user.call("use_library", json!({ "path": "line.json", "library": "conveyors", "version": version })).unwrap_err().to_string();
        assert!(!refused.contains("request"), "there is none waiting: {refused}");
    }
    assert_eq!(place.saved(), saved);

    let undone = user.call("undo_model", json!({ "path": "line.json" })).unwrap();
    assert!(undone.to_string().contains("upgrade the library conveyors from version 1 to 2"), "{undone}");
    assert_eq!(place.saved()["libraries"], json!({ "conveyors": 1 }));
}

#[test]
fn only_the_user_is_given_the_installed_versions() {
    let place = Place::new("window-installed");
    let input = json!({ "path": "line.json", "library": "conveyors" });
    let user = place.open(Source::Cli);
    let library = user.call("get_library", input.clone()).unwrap();
    assert_fits_its_schema(&user, "get_library", &library);
    assert_eq!(library["installed"], json!([1, 2, 10]), "in number order");
    assert!(place.open(Source::Mcp).call("get_library", input).unwrap().get("installed").is_none());
}

#[test]
fn a_first_use_adds_the_library_and_versions_that_would_meet_are_refused() {
    let place = Place::new("window-first-use");
    // Robots builds on conveyors 1, so upgrading conveyors alone makes two versions meet.
    let robots = json!({ "format_version": 1, "name": "robots", "version": 1, "libraries": { "conveyors": 1 }, "classes": [{ "name": "Loader", "parent": "conveyors/Belt" }] });
    place.home.write("libraries/robots/v1/library.json", &robots.to_string());
    let user = place.open(Source::Cli);
    let used = user.call("use_library", json!({ "path": "line.json", "library": "robots", "version": 1 })).unwrap();
    assert!(used.get("before").is_none(), "{used}");
    let saved = place.saved();
    assert_eq!(saved["libraries"], json!({ "conveyors": 1, "robots": 1 }));

    let refused = user.call("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2 })).unwrap_err().to_string();
    assert!(refused.contains("versions of `conveyors` would meet (the model version 2, `robots` version 1)") && refused.contains("in `versions`"), "{refused}");
    assert_eq!(place.saved(), saved);

    // Answered in `versions`, keeping both (spec issue 339, PR A3).
    user.call("use_library", json!({ "path": "line.json", "library": "conveyors", "version": 2, "versions": { "conveyors": "keep" } })).unwrap();
    assert_eq!(place.saved()["libraries"], json!({ "conveyors": { "version": 2, "kept": [1] }, "robots": 1 }));
}
