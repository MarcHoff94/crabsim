//! Saving the files with an undo history (ADR 0048, spec issue 475): a file is swapped whole, a
//! link stays one, a change the history can't keep says so, and on Windows a file another program
//! has open is tried again for a second. That a step saves every file or none is tested in
//! `src/saving.rs`, which can refuse one.

mod common;

use common::Setup;
use serde_json::{json, Value};

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Out","exit":1,"entrance":1}]}"#;

fn line(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": LINE }));
    setup
}

fn moved(x: f64) -> Value {
    json!({ "path": "line.json", "moves": [{ "name": "Out", "position": { "x": x, "y": 0 } }] })
}

#[test]
fn a_change_the_history_cant_keep_is_saved_and_says_it_cant_be_undone() {
    let mut setup = line("unkept");
    assert!(setup.ok("move_instances", moved(7.0)).get("cant_be_undone").is_none());

    // A folder in the history's place can't be opened as one, whoever runs the test.
    let crabsim = setup.folder.join(".crabsim");
    setup.catalogue = common::Setup::new("elsewhere").catalogue;
    for entry in std::fs::read_dir(&crabsim).unwrap().flatten() {
        if entry.file_name().to_string_lossy().starts_with("history.sqlite") {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }
    std::fs::create_dir(crabsim.join("history.sqlite")).unwrap();
    setup.catalogue = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&setup.folder.path, crabsim_catalogue::Source::Cli)).unwrap();

    let says = |answer: &Value| {
        let why = answer["cant_be_undone"].as_str().unwrap_or_else(|| panic!("{answer}")).to_string();
        assert!(why.contains("is saved, but it can't be undone, nor can those before it"), "{why}");
    };
    says(&setup.ok("move_instances", moved(8.0)));
    says(&setup.ok("run_commands", json!({ "path": "line.json", "commands": "move Out to 9 0" })));
    says(&setup.catalogue.call_together("line.json", vec![("move_instances".into(), moved(10.0))]).unwrap());
    says(&setup.ok("write_model", json!({ "path": "line.json", "text": LINE, "overwrite": true })));
    assert!(setup.folder.read("line.json").contains("Drain"));
    setup.ok("set_layout", json!({ "path": "layouts/hall.json" }));
    says(&setup.ok("set_layout", json!({ "path": "layouts/hall.json", "description": "Hall 3" })));
    let code = |text: &str| json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": text });
    setup.ok("write_code", code("// one"));
    says(&setup.ok("write_code", code("// two")));
    let changed = setup.folder.read("line.json").replace("\"x\": 6", "\"x\": 11");
    setup.folder.write("line.json", &changed);
    says(&setup.ok("adopt_model", json!({ "path": "line.json" })));
}

#[test]
fn a_file_that_isnt_one_is_refused_and_leaves_nothing() {
    let setup = line("in-the-way");
    setup.folder.write("copy.json/in the way", "");
    let refused = setup.err("copy_model", json!({ "from": "line.json", "to": "copy.json" }));
    assert_eq!(refused["kind"], "already_exists", "{refused}");
    assert_eq!(std::fs::read_dir(setup.folder.join(".crabsim/saving")).unwrap().count(), 0);
}

#[cfg(unix)]
mod on_unix {
    use super::*;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    #[test]
    fn a_link_stays_one_and_a_file_keeps_its_permissions() {
        let setup = line("link");
        std::fs::create_dir(setup.folder.join("kept")).unwrap();
        std::fs::rename(setup.folder.join("line.json"), setup.folder.join("kept/line 1.json")).unwrap();
        symlink("kept/line 1.json", setup.folder.join("line.json")).unwrap();
        std::fs::set_permissions(setup.folder.join("kept/line 1.json"), std::fs::Permissions::from_mode(0o640)).unwrap();
        setup.ok("move_instances", moved(7.0));
        assert!(std::fs::symlink_metadata(setup.folder.join("line.json")).unwrap().is_symlink());
        assert!(setup.folder.read("kept/line 1.json").contains("7.0"));
        assert_eq!(std::fs::metadata(setup.folder.join("kept/line 1.json")).unwrap().mode() & 0o777, 0o640);
        setup.ok("undo_model", json!({ "path": "line.json" }));
        assert!(std::fs::symlink_metadata(setup.folder.join("line.json")).unwrap().is_symlink());
    }

    /// Whoever has the file open while it is saved, such as a backup, reads the old one whole.
    #[test]
    fn a_file_is_swapped_never_written_over() {
        let setup = line("swapped");
        let before = setup.folder.read("line.json");
        let open = std::fs::File::open(setup.folder.join("line.json")).unwrap();
        setup.ok("move_instances", moved(7.0));
        assert_eq!(std::io::read_to_string(open).unwrap(), before);
        assert_ne!(setup.folder.read("line.json"), before);
    }

    /// `.crabsim` on another disk than the models, so nothing in it can be moved among them.
    #[test]
    fn a_folder_on_another_disk_is_saved_into_too() {
        let there = std::path::Path::new("/dev/shm").join(format!("crabsim-other-disk-{}", std::process::id()));
        let folder = common::TempFolder::new("crabsim-elsewhere");
        if std::fs::create_dir(&there).is_err() || std::fs::metadata(&there).unwrap().dev() == std::fs::metadata(&folder.path).unwrap().dev() {
            println!("there is no other disk here to try");
            return;
        }
        symlink(&there, folder.join(".crabsim")).unwrap();
        let catalogue = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.path, crabsim_catalogue::Source::Cli)).unwrap();
        common::call(&catalogue, "write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        common::call(&catalogue, "move_instances", moved(7.0)).unwrap();
        assert!(folder.read("line.json").contains("7.0"));
        common::call(&catalogue, "undo_model", json!({ "path": "line.json" })).unwrap();
        common::call(&catalogue, "copy_model", json!({ "from": "line.json", "to": "copy.json" })).unwrap();
        assert_eq!(folder.read("copy.json"), folder.read("line.json"));
        common::call(&catalogue, "delete_model", json!({ "path": "line.json" })).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&folder.path).unwrap().flatten().map(|entry| entry.file_name()).collect();
        left.sort();
        assert_eq!(left, [".crabsim", "copy.json"]);
        drop(catalogue);
        std::fs::remove_dir_all(&there).unwrap();
    }
}

/// Another program having a file open keeps it from being swapped only on Windows, by what it lets
/// others do meanwhile.
#[cfg(windows)]
mod on_windows {
    use super::*;
    use std::fs::File;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    const READ: u32 = 1;
    const WRITE: u32 = 2;
    const DELETE: u32 = 4;

    /// `file` as another program has it open, letting others do what `shares` says.
    fn open(setup: &Setup, file: &str, shares: u32) -> File {
        File::options().read(true).share_mode(shares).open(setup.folder.join(file)).unwrap()
    }

    #[test]
    fn a_file_held_open_is_refused_after_a_second_and_everything_stays() {
        let setup = line("held");
        setup.ok("move_instances", moved(7.0));
        // As a program that reads it and lets others only read, as one that lets them write, and
        // as one that lets nobody near it.
        for shares in [READ, READ | WRITE, 0] {
            let before = setup.folder.read("line.json");
            let history = setup.ok("get_history", json!({ "path": "line.json" }));
            let held = open(&setup, "line.json", shares);
            for (operation, input, nothing) in [("move_instances", moved(8.0), "changed"), ("undo_model", json!({ "path": "line.json" }), "undone"), ("delete_model", json!({ "path": "line.json" }), "changed")] {
                let since = Instant::now();
                let refused = setup.err(operation, input);
                let took = since.elapsed();
                println!("shares {shares}, {operation}, {took:?}: {refused}");
                // Undoing and deleting look at the file once before they open it.
                if shares != 0 || operation == "move_instances" {
                    let message = refused["message"].as_str().unwrap();
                    assert!(message.contains("another program has it open") && message.ends_with(&format!("Nothing was {nothing}")), "{message}");
                    assert!(took >= Duration::from_secs(1) && took < Duration::from_secs(3), "{took:?}");
                }
            }
            drop(held);
            assert_eq!(setup.folder.read("line.json"), before);
            assert_eq!(setup.ok("get_history", json!({ "path": "line.json" })), history);
            assert_eq!(std::fs::read_dir(setup.folder.join(".crabsim/saving")).unwrap().count(), 0);
        }
        setup.ok("move_instances", moved(8.0));
        setup.ok("undo_model", json!({ "path": "line.json", "steps": 2 }));
    }

    #[test]
    fn a_file_let_go_within_the_second_is_saved() {
        let setup = line("let-go");
        for (place, shares) in [READ, READ | WRITE].into_iter().enumerate() {
            let held = open(&setup, "line.json", shares);
            let letting_go = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(held);
            });
            let since = Instant::now();
            setup.ok("move_instances", moved(7.0 + place as f64));
            println!("shares {shares}, saved after {:?}", since.elapsed());
            letting_go.join().unwrap();
        }
        setup.ok("undo_model", json!({ "path": "line.json", "steps": 2 }));
    }

    /// Git, crabsim itself and most tools of today let others move a file they have open.
    #[test]
    fn a_file_open_in_a_program_that_lets_it_go_is_saved_at_once() {
        let setup = line("shared");
        let before = setup.folder.read("line.json");
        let held = open(&setup, "line.json", READ | WRITE | DELETE);
        let since = Instant::now();
        setup.ok("move_instances", moved(7.0));
        println!("saved after {:?}", since.elapsed());
        assert!(since.elapsed() < Duration::from_secs(1));
        assert_eq!(std::io::read_to_string(held).unwrap(), before);
    }

    #[test]
    fn a_file_the_user_made_read_only_is_refused_at_once() {
        let setup = line("read-only");
        let file = setup.folder.join("line.json");
        let set = |only: bool| {
            let mut permissions = std::fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(only);
            std::fs::set_permissions(&file, permissions).unwrap();
        };
        set(true);
        let since = Instant::now();
        let refused = setup.err("move_instances", moved(7.0));
        assert!(since.elapsed() < Duration::from_secs(1), "{refused}");
        assert!(!refused["message"].as_str().unwrap().contains("another program"), "{refused}");
        set(false);
    }
}
