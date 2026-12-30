//! What the window says of library folders (spec issue 478, F10), from what the catalogue finds.

use crabsim_catalogue::{AnotherLibrary, CheckLibrariesOutput, CheckedLibrary, FolderLibrary, FolderProblem, Kin, LibraryFolderView, LibraryLock};
use crabsim_window::library_folders::{lock_words, own_name_for, put_words, there, LibraryFolders, Offered, There};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

fn checked(library: &str, update: Option<u32>) -> CheckedLibrary {
    CheckedLibrary { library: library.into(), models: Vec::new(), update, skipped: false, folder: None, locked: None, others: Vec::new(), problem: None }
}

fn lock() -> LibraryLock {
    LibraryLock { user: "ana".into(), computer: "PC-7".into(), at: "2026-12-30T09:12:03Z".into() }
}

/// What the window knows once a check found `libraries`.
fn found(libraries: Vec<CheckedLibrary>, folders: Vec<FolderProblem>) -> LibraryFolders {
    let mut known = LibraryFolders::default();
    known.begin().unwrap();
    assert!(!known.came(Ok(CheckLibrariesOutput { libraries, folders })));
    known
}

fn offered(known: &LibraryFolders, used: &[(&str, u32)], drafts: &[&str]) -> Vec<Offered> {
    let drafts = drafts.iter().map(|draft| draft.to_string()).collect();
    known.offers(|library| used.iter().find(|(name, _)| *name == library).map(|(_, version)| *version), &drafts)
}

#[test]
fn a_newer_version_is_offered_to_the_open_model_only() {
    let mut known = found(vec![checked("belts", None), checked("conveyors", Some(3)), checked("robots", Some(2))], Vec::new());
    let conveyors = Offered { library: "conveyors".into(), from: 1, to: 3 };
    assert_eq!(offered(&known, &[("belts", 1), ("conveyors", 1)], &[]), std::slice::from_ref(&conveyors), "another model uses robots");
    assert!(offered(&known, &[("conveyors", 3)], &[]).is_empty(), "it uses that one");
    assert!(offered(&known, &[("conveyors", 1)], &["conveyors"]).is_empty(), "its draft would be left behind");

    known.skip("conveyors", true);
    assert!(offered(&known, &[("conveyors", 1)], &[]).is_empty());
    assert_eq!(known.skipped("conveyors"), Some(3));
    known.skip("conveyors", false);
    assert_eq!(offered(&known, &[("conveyors", 1)], &[]), [conveyors]);
    known.put_off = true;
    assert!(offered(&known, &[("conveyors", 1)], &[]).is_empty());
}

#[test]
fn a_check_is_due_as_a_project_opens_and_when_the_model_names_another_library() {
    let mut known = LibraryFolders::default();
    assert!(known.due(["conveyors"].into_iter()));
    let cancelled = known.begin().unwrap();
    assert!(!known.due(["conveyors"].into_iter()), "one is under way");
    assert!(known.begin().is_none());
    assert!(known.came(Err("no".into())), "another was asked for meanwhile");
    assert!(!known.due(["conveyors"].into_iter()), "one that failed isn't made over and over");
    assert!(known.due(["conveyors", "robots"].into_iter()));
    assert!(!cancelled.load(Ordering::Relaxed));
    let cancelled = known.begin().unwrap();
    drop(known);
    assert!(cancelled.load(Ordering::Relaxed), "closing the project ends it");
}

#[test]
fn the_panel_notes_what_cant_be_reached_or_used() {
    let mut conveyors = checked("conveyors", None);
    conveyors.others = vec![AnotherLibrary { folder: Some("S:\\Team".into()), certain: true }, AnotherLibrary { folder: None, certain: false }];
    conveyors.problem = Some("version 3 can't be installed: it is cut short".into());
    let mut robots = checked("robots", None);
    robots.problem = Some("no matter".into());
    let mut known = found(vec![conveyors, robots], vec![FolderProblem { folder: "T:\\Libraries".into(), problem: "The network path was not found. (os error 53)".into() }]);
    known.folders = Some(Ok(vec!["S:\\Team".into(), "T:\\Libraries".into()]));
    let notes = known.notes(|library| library == "conveyors");
    assert_eq!(notes[0], "T:\\Libraries can't be reached: The network path was not found.");
    assert_eq!(notes[1], "conveyors: version 3 can't be installed: it is cut short.");
    assert!(notes[2].starts_with("Another library called conveyors lies in S:\\Team."), "{notes:?}");
    assert!(notes[3].starts_with("A library called conveyors is installed in crabsim, and nothing tells"), "{notes:?}");
    assert_eq!(notes.len(), 4, "the open model doesn't use robots: {notes:?}");
    // Taken off the list, it is no matter any more.
    known.folders = Some(Ok(Vec::new()));
    assert_eq!(known.notes(|_| false), [""; 0]);
}

#[test]
fn a_lock_is_known_from_the_check_or_the_folders() {
    let mut known = found(vec![checked("conveyors", None)], Vec::new());
    let there = |library: &str, compared, locked| FolderLibrary { library: library.into(), versions: vec![1], file: None, description: None, locked, compared, problem: None };
    let libraries = vec![there("robots", None, Some(lock())), there("belts", Some(Kin::Another), Some(lock()))];
    assert!(known.looks());
    assert!(!known.looked(Ok(vec![LibraryFolderView { folder: "S:\\Team".into(), own: false, problem: None, libraries }])));
    assert!(known.lock("conveyors").is_none());
    assert_eq!(known.lock("robots"), Some(&lock()));
    assert!(known.lock("belts").is_none(), "another library's lock isn't this one's");
    known.locked("conveyors", Some(lock()));
    known.locked("robots", None);
    assert_eq!(known.lock("conveyors"), Some(&lock()));
    assert!(known.lock("robots").is_none());
    assert_eq!(lock_words(&lock()), "locked by ana on PC-7, 2026-12-30");
}

#[test]
fn a_library_in_a_folder_is_installed_new_or_another() {
    let library = |versions: Vec<u32>, compared| FolderLibrary { library: "conveyors".into(), versions, file: None, description: None, locked: None, compared, problem: None };
    let installed = |name: &str, version: u32| name == "conveyors" && version == 2;
    assert_eq!(there(&library(vec![1, 2], Some(Kin::Same)), installed), There::Installed);
    assert_eq!(there(&library(vec![1, 2, 3], Some(Kin::Same)), installed), There::New);
    assert_eq!(there(&library(vec![1], None), |_, _| false), There::New);
    assert_eq!(there(&library(vec![1, 2], Some(Kin::Another)), installed), There::Another);
    assert_eq!(there(&FolderLibrary { problem: Some("cut short".into()), ..library(vec![1], None) }, installed), There::Unread);
}

#[test]
fn a_library_of_ones_own_gets_a_free_name_and_putting_one_away_says_what_went() {
    assert_eq!(own_name_for("conveyors", &BTreeSet::new()), "my_conveyors");
    assert_eq!(own_name_for("conveyors", &["my_conveyors".to_string(), "my_conveyors_2".to_string()].into()), "my_conveyors_3");
    let put = |versions: serde_json::Value| put_words(&json!({ "library": "conveyors", "folder": "S:\\Team", "versions": versions }));
    assert_eq!(put(json!([1, 2, 3])), "conveyors v1, v2 and v3 lie in S:\\Team now, and each version you publish goes there too");
    assert_eq!(put(json!([4])), "conveyors v4 lies in S:\\Team now, and each version you publish goes there too");
    assert!(put(json!([])).starts_with("conveyors lies in S:\\Team already"));
}

#[test]
fn publishing_says_where_the_version_went() {
    let words = |published: serde_json::Value| crabsim_window::shared_libraries::published_words(&json!({ "published": published })).unwrap();
    assert_eq!(words(json!({ "library": "conveyors", "version": 2, "from_draft": true, "folder": "S:\\Team" })), "conveyors v2 is published and lies in S:\\Team, and this model uses it");
    let own = json!({ "library": "my_conveyors", "version": 1, "from_draft": true, "was": "conveyors", "still_brought_by": ["robots"] });
    assert_eq!(words(own), "my_conveyors v1 is published, and this model uses it in place of conveyors. robots still builds on conveyors, so what comes from there isn't of the classes of my_conveyors");
}
