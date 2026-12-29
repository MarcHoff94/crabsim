//! A library version built by an older crabsim (spec issue 339, question 3): built again from its
//! frozen sources, keeping its number, once a model calls its code where only a newer build of it
//! serves; left as it was built otherwise; its copies in the models folder and crabsim's home kept
//! alike; and an import telling a version by its files rather than by how it was built.

mod common;

use common::TempFolder;
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const HOME_COPY: &str = "libraries/routing/v1";

/// The module `routing` as crabsim builds it now.
fn built_now() -> Vec<u8> {
    std::fs::read(crabsim_code::testing::routing()).unwrap()
}

/// The same module as it was built with the interface's first addition: it declares its functions
/// with `1.1|`, and not what they give back.
fn built_before() -> Vec<u8> {
    let bytes = built_with(b'1');
    assert_eq!(addition(&bytes), 1);
    bytes
}

/// The same declaring `addition`, one digit, and not what its functions give back.
fn built_with(addition: u8) -> Vec<u8> {
    let mut bytes = built_now();
    let now = format!("1.{}|", crabsim_code::INTERFACE_ADDITION);
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(now.len()).position(|window| window == now.as_bytes()) {
        let start = at + found;
        let end = start + bytes[start..].iter().position(|byte| *byte == b'\n').expect("a declaration ends its line");
        bytes[start + 2] = addition;
        let gives = start + bytes[start..end].windows(2).position(|window| window == b"->").expect("it says what it gives back");
        bytes[gives..end].fill(b' ');
        at = end;
    }
    bytes
}

fn addition(bytes: &[u8]) -> u32 {
    crabsim_code::Library::addition_of(bytes).expect("a code module")
}

/// In -> Mill -> Out using the library `routing` version 1, whose Mill has `attributes`, with a
/// scenario and an expectation.
fn line(attributes: Value) -> String {
    json!({
        "format_version": 5,
        "libraries": { "routing": 1 },
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60" } },
            { "name": "Mill", "class": "Station", "attributes": attributes },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }],
        "scenarios": [{ "name": "Day", "length": "1h", "observations": 1, "runs_by_itself": false }],
        "expectations": [{ "id": "e1", "text": "Out.mus_in since start >= 3", "scenarios": ["Day"] }]
    })
    .to_string()
}

/// The library's code as an old module serves it, and where it doesn't.
fn passing() -> String {
    line(json!({ "process_time": "30", "distribution": { "code": { "function": "routing.pass" }, "default": "round_robin" } }))
}

fn observing() -> String {
    line(json!({ "process_time": "30", "on_change": { "failed": { "function": "routing.watch" } } }))
}

/// A models folder, with crabsim's home beside it.
struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    /// With `routing` version 1 installed, built before observers, with its sources or not.
    fn new(name: &str, sources: bool) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        install(&place.home, &built_before(), sources);
        place
    }

    fn open(&self) -> Catalogue {
        open(&self.folder, &self.home, Source::Cli)
    }

    /// The addition its version's module was built with, in the home and in the models folder.
    fn additions(&self) -> (u32, u32) {
        let of = |folder: &TempFolder| addition(&std::fs::read(folder.join(&format!("{HOME_COPY}/routing.wasm"))).unwrap());
        (of(&self.home), of(&self.folder))
    }
}

fn open(folder: &TempFolder, home: &TempFolder, source: Source) -> Catalogue {
    let mut settings = Settings::new(&folder.path, source);
    settings.home = Some(home.path.clone());
    Catalogue::open(settings).unwrap()
}

fn install(home: &TempFolder, module: &[u8], sources: bool) {
    home.write(&format!("{HOME_COPY}/library.json"), &json!({ "format_version": 1, "name": "routing", "version": 1, "code": ["routing"] }).to_string());
    if sources {
        let lib = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../code-examples/routing/src/lib.rs")).unwrap();
        home.write(&format!("{HOME_COPY}/routing/src/lib.rs"), &lib);
        home.write(&format!("{HOME_COPY}/routing/Cargo.toml"), "# as the crabsim that published it wrote it\n");
    }
    std::fs::write(home.join(&format!("{HOME_COPY}/routing.wasm")), module).unwrap();
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    common::assert_fits_unless_edited(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    common::call(catalogue, name, input).expect_err("should be refused").to_json()
}

fn write(catalogue: &Catalogue, path: &str, text: &str) {
    ok(catalogue, "write_model", json!({ "path": path, "text": text, "overwrite": true }));
}

fn run(catalogue: &Catalogue, path: &str) -> String {
    let started = ok(catalogue, "start_run", json!({ "model": path, "length": "1h", "observations": 1 }));
    catalogue.wait_for_runs();
    let run = started["run"].as_str().unwrap().to_string();
    assert_eq!(ok(catalogue, "run_status", json!({ "run": run }))["state"], "done");
    run
}

/// Whether the scenario Day's check is current, and what changed since.
fn day(catalogue: &Catalogue, path: &str) -> (Value, Value) {
    let status = ok(catalogue, "get_status", json!({ "path": path }));
    (status["scenarios"][0]["current"].clone(), status["scenarios"][0]["changed_files"].clone())
}

/// Gives crabsim's home the Rust this checkout builds with, if it has what modules need.
#[cfg(unix)]
fn install_this_rust(home: &Path) -> bool {
    use crabsim_catalogue::rust;
    let Ok(output) = std::process::Command::new("rustc").args(["--print", "sysroot"]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return false };
    let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if !sysroot.join("lib/rustlib/wasm32-unknown-unknown").is_dir() || !sysroot.join("bin/cargo").is_file() {
        return false;
    }
    let root = rust::Toolchain::folder(home);
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&sysroot, root.join("sysroot")).unwrap();
    rust::finish(&root).unwrap();
    true
}

#[cfg(unix)]
#[test]
fn a_run_builds_an_older_version_again_only_once_a_model_needs_it() {
    let place = Place::new("rebuild", true);
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let user = place.open();
    // What an older module serves runs it as it was built.
    write(&user, "passing.json", &passing());
    ok(&user, "build_code", json!({ "path": "passing.json" }));
    ok(&user, "run_scenarios", json!({ "path": "passing.json" }));
    user.wait_for_runs();
    assert_eq!(place.additions(), (1, 1));
    assert_eq!(day(&user, "passing.json"), (json!(true), Value::Null));

    // An observer needs a newer build. One that doesn't build leaves the old one as it was.
    write(&user, "observing.json", &observing());
    let lib = format!("{HOME_COPY}/routing/src/lib.rs");
    let sources = place.folder.read(&lib);
    place.folder.write(&lib, &format!("{sources}fn broken() -> {{\n"));
    let error = refused(&user, "start_run", json!({ "model": "observing.json", "length": "1h" }));
    assert!(error["message"].as_str().unwrap().contains("library `routing` version 1 doesn't build: src/lib.rs:"), "{error}");
    assert_eq!(place.additions(), (1, 1));
    place.folder.write(&lib, &sources);
    // Validating builds it, in the models folder and the home.
    assert_eq!(ok(&user, "validate_model", json!({ "path": "observing.json" }))["problems"], json!([]));
    let now = crabsim_code::INTERFACE_ADDITION;
    assert_eq!(place.additions(), (now, now));
    let ran = run(&user, "observing.json");
    // The version is as it was: its number and its sources.
    let versions = ok(&user, "query_results", json!({ "sql": format!("SELECT library, version FROM run_libraries WHERE run = '{ran}'") }));
    assert_eq!(versions["rows"], json!([["routing", 1]]));
    // The run records the module it ran, and a check of the one before is outdated.
    let hashes = ok(&user, "query_results", json!({ "sql": "SELECT count(DISTINCT hash) FROM code_modules" }));
    assert_eq!(hashes["rows"], json!([[2]]));
    assert_eq!(day(&user, "passing.json"), (json!(false), json!([format!("{HOME_COPY}/routing.wasm")])));

    // Built once: the next run runs the same module.
    let before = std::fs::read(place.folder.join(&format!("{HOME_COPY}/routing.wasm"))).unwrap();
    std::fs::remove_dir_all(crabsim_catalogue::rust::Toolchain::folder(&place.home.path)).unwrap();
    run(&user, "observing.json");
    assert_eq!(std::fs::read(place.folder.join(&format!("{HOME_COPY}/routing.wasm"))).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn build_code_and_a_variant_build_it_again_too() {
    let place = Place::new("rebuild-asked", true);
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let now = crabsim_code::INTERFACE_ADDITION;
    let user = place.open();
    write(&user, "line.json", &observing());
    ok(&user, "build_code", json!({ "path": "line.json" }));
    assert_eq!(addition(&std::fs::read(place.home.join(&format!("{HOME_COPY}/routing.wasm"))).unwrap()), now);

    // The model's own hooks do with the old module, a variant's process time doesn't.
    install(&place.home, &built_before(), true);
    let _ = std::fs::remove_dir_all(place.folder.join("libraries"));
    write(&user, "line.json", &passing());
    let variant = json!({ "label": "by code", "commands": "set Mill.process_time {\"code\": {\"function\": \"routing.own_time\"}, \"default\": \"30\"}" });
    ok(&user, "start_run", json!({ "model": "line.json", "length": "1h", "observations": 1, "variants": [variant] }));
    user.wait_for_runs();
    assert_eq!(place.additions(), (now, now));
}

#[test]
fn without_rust_it_says_what_to_do_and_takes_a_newer_build_there_is() {
    let place = Place::new("rebuild-no-rust", true);
    let user = place.open();
    write(&user, "passing.json", &passing());
    run(&user, "passing.json");
    write(&user, "observing.json", &observing());
    let error = refused(&user, "start_run", json!({ "model": "observing.json", "length": "1h" }));
    assert_eq!(error["kind"], "not_allowed");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("library `routing` version 1 was built by an older crabsim") && message.contains("call build_code"), "{message}");
    assert_eq!(place.additions(), (1, 1));

    // A copy with other sources is another library's, not a build of this one.
    install(&place.home, &built_now(), true);
    let lib = format!("{HOME_COPY}/routing/src/lib.rs");
    let sources = place.home.read(&lib);
    place.home.write(&lib, &format!("{sources}// changed\n"));
    refused(&user, "start_run", json!({ "model": "observing.json", "length": "1h" }));
    // Nor does one a later crabsim built serve here, and it stays as it is.
    place.home.write(&lib, &sources);
    let later = built_with(b'9');
    std::fs::write(place.home.join(&format!("{HOME_COPY}/routing.wasm")), &later).unwrap();
    refused(&user, "start_run", json!({ "model": "observing.json", "length": "1h" }));
    assert_eq!(place.additions(), (9, 1));
    // With the same, however its Cargo.toml was left by a build, the newer build is taken.
    std::fs::write(place.home.join(&format!("{HOME_COPY}/routing.wasm")), built_now()).unwrap();
    place.home.write(&format!("{HOME_COPY}/routing/Cargo.lock"), "# left by a build\n");
    run(&user, "observing.json");
    let now = crabsim_code::INTERFACE_ADDITION;
    assert_eq!(place.additions(), (now, now));
}

/// Every download fails.
struct NothingServed;

impl crabsim_catalogue::rust::Fetch for NothingServed {
    fn fetch(&self, _: &str, _: &mut dyn std::io::Write, _: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        Err("not found".to_string())
    }
}

/// What the window builds before it runs a model on its canvas, without `start_run`.
#[test]
fn the_window_asks_what_a_run_builds_first_and_has_it_built() {
    let place = Place::new("rebuild-window", true);
    let user = place.open();
    write(&user, "passing.json", &passing());
    run(&user, "passing.json");
    write(&user, "observing.json", &observing());
    let read = |path: &str| user.read_text(path, &place.folder.read(path)).model.clone();
    assert!(user.libraries_to_build("passing.json", &read("passing.json")).is_empty());
    let model = read("observing.json");
    assert_eq!(user.libraries_to_build("observing.json", &model), ["library routing version 1"]);
    let error = user.build_libraries_to_run("observing.json", &model, &|| false).unwrap_err();
    assert_eq!(error.to_json()["kind"], "not_allowed");
    assert_eq!(user.rust_wanted(), None, "the window asks the user itself");
    assert!(!user.build_installs_rust());
    // Once the user allowed it, Rust is installed first.
    ok(&user, "allow_rust", json!({ "for_good": false }));
    assert!(user.build_installs_rust());
    user.set_fetch(std::sync::Arc::new(NothingServed));
    let error = user.build_libraries_to_run("observing.json", &model, &|| false).unwrap_err();
    assert!(error.message.contains("installing Rust"), "{error}");
    std::fs::write(place.home.join(&format!("{HOME_COPY}/routing.wasm")), built_now()).unwrap();
    user.build_libraries_to_run("observing.json", &model, &|| false).unwrap();
    assert!(user.libraries_to_build("observing.json", &model).is_empty());
    let now = crabsim_code::INTERFACE_ADDITION;
    assert_eq!(place.additions(), (now, now));
}

#[test]
fn a_version_kept_beside_another_is_known_by_its_own_name() {
    let place = Place::new("rebuild-kept", false);
    let library = |name: &str, version: u32, uses: Value| json!({ "format_version": 1, "name": name, "version": version, "libraries": uses, "code": if name == "routing" { json!(["routing"]) } else { json!([]) },
        "classes": if name == "cells" { json!([{ "name": "Cell", "parent": "Station", "attributes": { "on_change": { "failed": { "function": "routing.watch" } } } }]) } else { json!([]) } });
    place.home.write("libraries/routing/v2/library.json", &library("routing", 2, json!({})).to_string());
    std::fs::write(place.home.join("libraries/routing/v2/routing.wasm"), built_now()).unwrap();
    place.home.write("libraries/cells/v1/library.json", &library("cells", 1, json!({ "routing": 1 })).to_string());
    let mut model: Value = serde_json::from_str(&line(json!({ "process_time": "30" }))).unwrap();
    model["libraries"] = json!({ "routing": { "version": 2, "kept": [1] }, "cells": 1 });
    model["instances"][1]["class"] = json!("cells/Cell");
    let user = place.open();
    write(&user, "line.json", &model.to_string());
    let error = refused(&user, "start_run", json!({ "model": "line.json", "length": "1h" }));
    assert!(error["message"].as_str().unwrap().contains("library `routing` version 1 was built by an older crabsim"), "{error}");
}

#[test]
fn one_without_sources_cant_be_built_again() {
    let place = Place::new("rebuild-no-sources", false);
    let user = place.open();
    write(&user, "line.json", &observing());
    let error = refused(&user, "start_run", json!({ "model": "line.json", "length": "1h" }));
    assert!(error["message"].as_str().unwrap().contains("it holds no sources to build it again from"), "{error}");
}

#[test]
fn an_import_tells_a_version_by_its_files_not_by_how_it_was_built() {
    let from = Place::new("rebuild-from", true);
    install(&from.home, &built_now(), true);
    from.home.write(&format!("{HOME_COPY}/routing/Cargo.toml"), "# as another computer's build left it\n");
    let file = from.folder.join("routing-v1.crablib");
    ok(&from.open(), "export_library", json!({ "library": "routing" }));

    // The installed one was built before: the import brings the newer build, and says so.
    let to = Place::new("rebuild-to", true);
    let user = to.open();
    let import = json!({ "file": file.display().to_string() });
    let imported = ok(&user, "import_library", import.clone());
    assert_eq!((&imported["imported"], &imported["libraries"][0]["outcome"]), (&json!(true), &json!("same")), "{imported}");
    assert!(imported["warnings"].to_string().contains("its code as built by a newer crabsim was taken"), "{imported}");
    let module = to.home.join(&format!("{HOME_COPY}/routing.wasm"));
    assert_eq!(std::fs::read(&module).unwrap(), built_now());

    // One built as late otherwise stays, and so does a newer one.
    let otherwise = [built_now(), vec![0, 3, 1, b'x', 7]].concat();
    std::fs::write(&module, &otherwise).unwrap();
    let again = ok(&user, "import_library", import.clone());
    assert_eq!((&again["libraries"][0]["outcome"], again.get("warnings")), (&json!("same"), None), "{again}");
    assert_eq!(std::fs::read(&module).unwrap(), otherwise);

    // Other sources are a clash as ever.
    to.home.write(&format!("{HOME_COPY}/routing/src/lib.rs"), "// other code\n");
    assert_eq!(ok(&user, "import_library", import)["libraries"][0]["outcome"], "clash");
}
