//! A project read from what the caller gives rather than a folder (ADR 0049, spec issue 478, F2):
//! its libraries, a draft, code modules and layout from a tree held in memory, as a crabsim file
//! gives them, with nothing of it on the disk; and the same from a folder.

use crabsim::SimTime;
use crabsim_model::crabsim_code::{testing, Options};
use crabsim_model::{load, load_with_libraries, rename_in_file_with, FileTree, LibraryNames, LibraryPlaces, Model, Renamed, Stamp, TreeFolder};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Files by their paths, said to lie in `Seat line.crabsim`.
#[derive(Default)]
struct InMemory(BTreeMap<String, Vec<u8>>);

impl InMemory {
    fn of(files: &[(&str, Vec<u8>)]) -> TreeFolder {
        TreeFolder::new(Arc::new(InMemory(files.iter().map(|(path, bytes)| (path.to_string(), bytes.clone())).collect())))
    }
}

/// The path of `file` from `folder`, `""` for the whole tree, if it is in there.
fn inside<'a>(file: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() { Some(file) } else { file.strip_prefix(folder)?.strip_prefix('/') }
}

impl FileTree for InMemory {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.0.get(path).cloned().ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn has_file(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    fn has_folder(&self, path: &str) -> bool {
        path.is_empty() || self.0.keys().any(|file| inside(file, path).is_some())
    }

    fn files(&self, folder: &str) -> Vec<String> {
        self.0.keys().filter_map(|file| inside(file, folder)).filter(|name| !name.contains('/')).map(str::to_string).collect()
    }

    fn folders(&self, folder: &str) -> Vec<String> {
        let folders = self.0.keys().filter_map(|file| Some(inside(file, folder)?.split_once('/')?.0.to_string()));
        folders.collect::<BTreeSet<_>>().into_iter().collect()
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        self.0.get(path).map(|bytes| Stamp { size: bytes.len() as u64, modified: None })
    }

    fn place(&self, path: &str) -> PathBuf {
        Path::new("Seat line.crabsim").join(path)
    }
}

fn text(file: &Value) -> Vec<u8> {
    file.to_string().into_bytes()
}

fn routing() -> Vec<u8> {
    std::fs::read(testing::routing()).unwrap()
}

/// The example model in `code-examples/routing`, its module `routing` in `code/`.
fn every_nth() -> Value {
    serde_json::from_str(&std::fs::read_to_string(testing::repository().join("code-examples/routing/every-nth.json")).unwrap()).unwrap()
}

/// A library holding the module `routing` and a pallet.
fn library(version: u32, length: f64) -> Value {
    json!({ "format_version": 2, "name": "routing", "version": version, "code": ["routing"], "classes": [{ "name": "Pallet", "parent": "MU", "attributes": { "length": length } }] })
}

/// `every_nth` using the library at version 2.
fn using_the_library() -> Value {
    let mut file = every_nth();
    file["libraries"] = json!({ "routing": 2 });
    file
}

fn length_of_pallet(model: &Model) -> f64 {
    model.resolve_class("routing/Pallet").unwrap().attributes.length.unwrap()
}

/// How many events an hour of the model with its code takes.
fn events(model: &Model, project: impl Into<TreeFolder>) -> usize {
    let description = model.to_description_in(project, Some("line.json"), Options::default()).expect("a model that builds with its code");
    let mut run = description.build(0);
    run.set_recording(crabsim::Recording::ALL);
    let begun = run.init().unwrap().len();
    begun + run.advance_to(SimTime::from_secs(3_600)).unwrap().len()
}

#[test]
fn a_model_runs_with_libraries_and_code_that_lie_on_no_disk() {
    let project = InMemory::of(&[("code/routing.wasm", routing())]);
    let shared = load(&every_nth().to_string()).unwrap();
    let expected = events(&shared, &project);
    assert!(expected > 100);

    // The model's own module comes before the shared one.
    let own = InMemory::of(&[("code/models/line/routing.wasm", routing()), ("code/routing.wasm", b"not a module".to_vec())]);
    assert_eq!(events(&shared, &own), expected);

    // A library in the project, one installed elsewhere and a draft of it, each with its module.
    let version = |file: Value| vec![("libraries/routing/v2/library.json", text(&file)), ("libraries/routing/v2/routing.wasm", routing())];
    let project = InMemory::of(&version(library(2, 1.2)));
    let model = load_with_libraries(&using_the_library().to_string(), &LibraryPlaces::new(&project)).unwrap();
    assert_eq!(length_of_pallet(&model), 1.2);
    assert_eq!(events(&model, &project), expected);
    let linked = &model.linked[0];
    assert_eq!(linked.files.place(), Path::new("Seat line.crabsim/libraries/routing/v2"));
    assert_eq!(linked.files.place_of(&linked.wasm_file()), Path::new("Seat line.crabsim/libraries/routing/v2/routing.wasm"));

    let empty = InMemory::of(&[]);
    let home = InMemory::of(&[("v/routing/v2/library.json", text(&library(2, 1.4))), ("v/routing/v2/routing.wasm", routing())]);
    let model = load_with_libraries(&using_the_library().to_string(), &LibraryPlaces::new(&empty).and_installed(home.folder("v"))).unwrap();
    assert_eq!(length_of_pallet(&model), 1.4);
    assert_eq!(events(&model, &empty), expected, "its module is read from where the library is");

    let mut files = version(library(2, 1.2));
    files.extend([("drafts/routing/library.json", text(&library(2, 1.6))), ("drafts/routing/routing.wasm", routing())]);
    let project = InMemory::of(&files);
    let places = LibraryPlaces::new(&project).and_draft("routing", project.folder("drafts/routing"));
    let model = load_with_libraries(&using_the_library().to_string(), &places).unwrap();
    assert_eq!(length_of_pallet(&model), 1.6);
    assert_eq!(events(&model, &project), expected);

    // A rename asks the modules which parameters hold an object.
    let mut renamed = using_the_library();
    let names = LibraryNames { code: Some(model.code_files(&project, Some("line.json"))), ..model.library_names() };
    assert_eq!(rename_in_file_with(&mut renamed, Renamed::Instance, "Left", "Line A", &names), []);
    assert_eq!(renamed["instances"][1]["attributes"]["distribution"]["code"]["with"]["left"], "Line A");
}

#[test]
fn what_is_missing_in_a_tree_is_said_with_its_place() {
    let empty = InMemory::of(&[]);
    let said = |file: Value, project: &TreeFolder| -> Vec<String> {
        match load_with_libraries(&file.to_string(), &LibraryPlaces::new(project)) {
            Ok(model) => model.load_code(project, Some("line.json")).1,
            Err(problems) => problems,
        }
        .iter()
        .map(|problem| problem.message.clone())
        .collect()
    };
    assert_eq!(said(every_nth(), &empty), ["there is no code module `routing`: no file code/routing.wasm"]);
    let missing = said(using_the_library(), &empty);
    assert!(missing[0].contains("library `routing` version 2 isn't installed") && missing[0].contains("Seat line.crabsim"), "{missing:?}");
    let unbuilt = said(using_the_library(), &InMemory::of(&[("libraries/routing/v2/library.json", text(&library(2, 1.2)))]));
    assert!(unbuilt[0].contains("library `routing` version 2 has no built code module at") && unbuilt[0].contains("Seat line.crabsim"), "{unbuilt:?}");
    // Phase 4's library, its sources there and not built.
    let phase_4 = said(using_the_library(), &InMemory::of(&[("code/lib/routing/v2/src/lib.rs", Vec::new())]));
    assert!(phase_4.iter().any(|message| message.contains("version 2")), "{phase_4:?}");
}

#[test]
fn a_layout_and_its_drawings_are_looked_up_in_the_tree() {
    let layout = json!({ "layout_version": 1, "drawings": [{ "file": "machines.dxf" }] });
    let mut file = every_nth();
    file["layout"] = json!({ "name": "hall 3" });
    let model = load(&file.to_string()).unwrap();
    let there = InMemory::of(&[("layouts/hall 3.json", text(&layout)), ("layouts/drawings/machines.dxf", Vec::new())]);
    let read = model.layout_in(&there).unwrap().expect("the layout it names");
    assert_eq!(model.layout_warnings(&there), []);
    assert_eq!(read.warnings(&there), []);

    let misspelt = InMemory::of(&[("layouts/hall 4.json", text(&layout)), ("layouts/drawings/machine.dxf", Vec::new())]);
    let warnings = model.layout_warnings(&misspelt);
    assert!(warnings[0].message.contains("did you mean `hall 4`?"), "{warnings:?}");
    let warnings = read.warnings(&misspelt);
    assert!(warnings[0].message.contains("did you mean `machine.dxf`?"), "{warnings:?}");
}

#[test]
fn a_folder_on_the_disk_reads_as_a_tree_does() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("file-tree");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("a/b.txt")).unwrap();
    for (file, bytes) in [("a/one.TXT", &b"one"[..]), ("a/two.txt", b"\xff"), ("a/three.json", b"{}")] {
        std::fs::write(root.join(file), bytes).unwrap();
    }
    let folder = TreeFolder::from(&root);
    let inside = folder.folder("a");
    assert_eq!(inside.place(), root.join("a"));
    assert_eq!(inside, TreeFolder::from(root.join("a")), "the same place, however it was reached");
    assert_eq!(inside.folder(""), inside);
    assert_eq!(folder.read_text("a/one.TXT").unwrap(), "one");
    assert_eq!(inside.read("one.TXT").unwrap(), b"one");
    assert_eq!(inside.read_text("two.txt").unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(inside.read("four.txt").unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(inside.has_file("one.TXT") && !inside.has_file("b.txt") && !inside.has_file("four.txt"));
    assert!(inside.has_folder("b.txt") && !inside.has_folder("one.TXT") && folder.has_folder("a"));
    // What lies directly in it, sorted, a folder called like a file among the folders.
    assert_eq!(inside.files(), ["one.TXT", "three.json", "two.txt"]);
    assert_eq!((inside.folders(), folder.folders(), folder.files()), (vec!["b.txt".to_string()], vec!["a".to_string()], Vec::new()));
    let gone = folder.folder("gone");
    assert!(gone.files().is_empty() && gone.folders().is_empty());
    let stamp = inside.stamp("one.TXT").expect("a file has a stamp");
    assert!(stamp.size == 3 && stamp.modified.is_some());
    assert_eq!((inside.stamp("b.txt"), inside.stamp("four.txt")), (None, None));
}
