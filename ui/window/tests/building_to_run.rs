//! A run on the canvas of a model whose library version was built by an older crabsim (spec issue
//! 339, question 3): what it builds first, away from the drawing thread, and what keeps it from
//! it. No window.

use crabsim_catalogue::{Settings, Source};
use crabsim_window::code_window::BuildRefused;
use crabsim_window::view::ViewState;
use crabsim_window::workspace::{Came, Workspace};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const VERSION: &str = "libraries/routing/v1";
const NAMED: &str = "library routing version 1";

/// The module `routing` as crabsim builds it now.
fn now() -> Vec<u8> {
    std::fs::read(crabsim_code::testing::routing()).unwrap()
}

/// The same as it was built with the interface's first addition: it declares its functions with
/// `1.1|`, and not what they give back.
fn before() -> Vec<u8> {
    let mut bytes = now();
    let declared = format!("1.{}|", crabsim_code::INTERFACE_ADDITION);
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(declared.len()).position(|window| window == declared.as_bytes()) {
        let start = at + found;
        let end = start + bytes[start..].iter().position(|byte| *byte == b'\n').expect("a declaration ends its line");
        bytes[start + 2] = b'1';
        let gives = start + bytes[start..end].windows(2).position(|window| window == b"->").expect("it says what it gives back");
        bytes[gives..end].fill(b' ');
        at = end;
    }
    bytes
}

/// In -> Mill -> Out, whose Mill has `attributes`, with a scenario.
fn line(attributes: Value) -> String {
    json!({
        "format_version": 5,
        "libraries": { "routing": 1 },
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "60" } },
            { "name": "Mill", "class": "Station", "position": { "x": 5, "y": 0 }, "attributes": attributes },
            { "name": "Out", "class": "Drain", "position": { "x": 10, "y": 0 } }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }],
        "scenarios": [{ "name": "Timed", "length": "1h", "changes": [{ "objects": ["Mill"], "attribute": "process_time", "value": "45s" }] }]
    })
    .to_string()
}

/// What the old module serves.
fn passing() -> String {
    line(json!({ "process_time": "30", "distribution": { "code": { "function": "routing.pass" }, "default": "round_robin" } }))
}

/// An observer, which needs a newer build.
fn observing() -> String {
    line(json!({ "process_time": "30", "on_change": { "failed": { "function": "routing.watch" } } }))
}

/// A folder with crabsim's home and a models folder, both with the version as it was built before.
struct Place(PathBuf);

impl Place {
    fn new(text: &str) -> Place {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("crabsim-ui-building-to-run-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        let place = Place(root);
        let lib = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../code-examples/routing/src/lib.rs")).unwrap();
        for folder in ["home", "models"] {
            let version = place.0.join(folder).join(VERSION);
            std::fs::create_dir_all(version.join("routing/src")).unwrap();
            std::fs::write(version.join("library.json"), json!({ "format_version": 1, "name": "routing", "version": 1, "code": ["routing"] }).to_string()).unwrap();
            std::fs::write(version.join("routing/src/lib.rs"), &lib).unwrap();
            std::fs::write(version.join("routing/Cargo.toml"), "# as the crabsim that published it wrote it\n").unwrap();
            std::fs::write(version.join("routing.wasm"), before()).unwrap();
        }
        place.write(text);
        place
    }

    /// Writes the model file as an editor of files does.
    fn write(&self, text: &str) {
        std::fs::write(self.0.join("models/line.json"), text).unwrap();
    }

    fn settings(&self) -> Settings {
        let mut settings = Settings::new(self.0.join("models"), Source::Ui);
        settings.home = Some(self.0.join("home"));
        settings
    }

    fn open(&self) -> Workspace {
        let mut workspace = Workspace::open_with(self.settings());
        assert!(workspace.open_model("line.json"), "it opens");
        workspace
    }

    /// Puts a newer build in the home, which is taken without any Rust.
    fn a_newer_build(&self) {
        std::fs::write(self.0.join("home").join(VERSION).join("routing.wasm"), now()).unwrap();
    }

    /// Gives the home the Rust this checkout builds with, if it has what modules need.
    #[cfg(unix)]
    fn install_this_rust(&self) -> bool {
        use crabsim_catalogue::rust;
        let Ok(output) = std::process::Command::new("rustc").args(["--print", "sysroot"]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return false };
        let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        if !sysroot.join("lib/rustlib/wasm32-unknown-unknown").is_dir() || !sysroot.join("bin/cargo").is_file() {
            return false;
        }
        let root = rust::Toolchain::folder(&self.0.join("home"));
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&sysroot, root.join("sysroot")).unwrap();
        rust::finish(&root).unwrap();
        true
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Takes frames until the build is answered.
fn built(workspace: &mut Workspace) -> Result<(), BuildRefused> {
    let since = Instant::now();
    loop {
        for came in workspace.came() {
            if let Came::Built(built) = came {
                return built;
            }
        }
        assert!(since.elapsed() < Duration::from_secs(120), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(unix)]
#[test]
fn an_older_version_is_built_for_the_run_while_the_window_goes_on() {
    let place = Place::new(&observing());
    if !place.install_this_rust() {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let mut workspace = place.open();
    assert_eq!(workspace.builds_first(), [NAMED]);
    assert!(workspace.problem_count() > 0 && workspace.building().is_none());
    // Its problem doesn't keep the run controls from being pressed.
    let mut view = ViewState::new(workspace.description());
    view.set_flaws(workspace.flaws().unwrap());
    assert!(view.fix_first().is_some());
    view.set_builds_first(workspace.builds_first());
    assert_eq!(view.fix_first(), None);

    let pressed = Instant::now();
    workspace.build_to_run();
    workspace.build_to_run();
    let took = pressed.elapsed();
    assert!(took < Duration::from_millis(100), "the drawing thread waited {took:?}");
    assert_eq!(workspace.building(), Some(&[NAMED.to_string()][..]));
    built(&mut workspace).unwrap();
    assert!(workspace.building().is_none());
    workspace.apply_pending();
    assert_eq!((workspace.problem_count(), workspace.builds_first().len()), (0, 0));
    assert!(workspace.came().iter().all(|came| !matches!(came, Came::Built(_))), "answered once");
}

#[test]
fn a_scenario_is_played_once_the_model_is_built_and_another_model_starts_nothing() {
    let place = Place::new(&observing());
    std::fs::write(place.0.join("models/passing.json"), passing()).unwrap();
    let mut workspace = place.open();
    workspace.play(Some("Timed"));
    place.a_newer_build();
    workspace.build_to_run();
    built(&mut workspace).unwrap();
    workspace.apply_pending();
    assert!(workspace.builds_first().is_empty());
    assert!(workspace.playing().is_some_and(|playing| playing.name == "Timed" && playing.run.is_ok()));

    // What the old build serves needs no other, and what is built for a model left starts nothing.
    let place = Place::new(&observing());
    std::fs::write(place.0.join("models/passing.json"), passing()).unwrap();
    let mut workspace = place.open();
    workspace.build_to_run();
    assert!(workspace.open_model("passing.json"));
    assert_eq!((workspace.problem_count(), workspace.builds_first().len()), (0, 0));
    assert!(workspace.building().is_none());
    std::thread::sleep(Duration::from_millis(500));
    assert!(workspace.came().iter().all(|came| !matches!(came, Came::Built(_))));
}

#[test]
fn without_rust_the_user_is_asked_for_it() {
    let place = Place::new(&observing());
    let mut workspace = place.open();
    workspace.build_to_run();
    assert_eq!(built(&mut workspace), Err(BuildRefused::RustNotAllowed));
    assert_eq!(workspace.builds_first(), [NAMED], "it can be asked again");
    assert!(workspace.building().is_none());
    assert_eq!(workspace.rust_wanted(), None, "no agent wished for it");
}

#[test]
fn a_model_changed_while_it_is_built_starts_nothing() {
    let place = Place::new(&observing());
    let mut workspace = place.open();
    place.a_newer_build();
    // The window hasn't seen this change yet.
    place.write(&observing().replace("\"60\"", "\"40\""));
    workspace.build_to_run();
    let Err(BuildRefused::Said(why)) = built(&mut workspace) else { panic!("the run would start on a model nobody saw") };
    assert!(why.contains("the model changed meanwhile"), "{why}");
}

#[test]
fn problems_a_build_doesnt_mend_keep_the_run_from_starting_after_it() {
    let place = Place::new(&observing().replace("routing.watch", "routing.nowhere"));
    let mut workspace = place.open();
    place.a_newer_build();
    assert_eq!(workspace.builds_first(), [NAMED]);
    workspace.build_to_run();
    built(&mut workspace).unwrap();
    workspace.apply_pending();
    assert_eq!(workspace.problem_count(), 1);
    assert!(workspace.builds_first().is_empty(), "a run isn't built for again and again");
}
