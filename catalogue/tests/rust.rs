//! The Rust crabsim builds code modules with (spec issue 156, PR 3b-2): installed only once the
//! user allows it, from archives checked by their SHA-256, then `build_code` building a model's
//! own modules offline, and a run building a module whose sources changed.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::rust::{self, Archive, Fetch, Pins};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Split","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"5"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Split","exit":1,"entrance":1},
  {"from":"Split","to":"Out","exit":1,"entrance":1}]}"#;

/// A models folder and crabsim's own folder beside it, with catalogues on them.
struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        let place = Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) };
        place.open(Source::Cli).call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        place
    }

    fn open(&self, source: Source) -> Catalogue {
        let mut settings = Settings::new(&self.folder.path, source);
        settings.home = Some(self.home.path.clone());
        Catalogue::open(settings).unwrap()
    }
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = common::call(catalogue, name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    assert_fits_its_schema(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    catalogue.call(name, input).expect_err("should be refused").to_json()
}

/// Serves archives from memory.
struct Served(Vec<(String, Vec<u8>)>);

impl Fetch for Served {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        let bytes = &self.0.iter().find(|(served, _)| served == url).ok_or("not found")?.1;
        rust::copy_with_progress(&mut bytes.as_slice(), into, Some(bytes.len() as u64), progress)
    }
}

/// A Rust installer archive holding `component` with the files given, as tar.gz.
fn archive(top: &str, component: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut add = |path: String, text: &str| {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, path, text.as_bytes()).unwrap();
    };
    add(format!("{top}/components"), &format!("{component}\n"));
    add(format!("{top}/{component}/manifest.in"), "file:bin/x\n");
    for (path, text) in files {
        add(format!("{top}/{component}/{path}"), text);
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn sha256(bytes: &[u8]) -> &'static str {
    use sha2::Digest;
    let hash: String = sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    Box::leak(hash.into_boxed_str())
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Three small archives standing for rustc, cargo and the WebAssembly standard library, and
/// their pins; `wrong` gives the standard library a SHA-256 it doesn't have.
fn served(wrong: bool) -> (Served, Pins) {
    let rustc = archive("rustc-x", "rustc", &[("bin/rustc", "rustc"), ("lib/librustc.so", "lib")]);
    let cargo = archive("cargo-x", "cargo", &[("bin/cargo", "cargo")]);
    let std = archive("rust-std-x", "rust-std-wasm32-unknown-unknown", &[("lib/rustlib/wasm32-unknown-unknown/lib/libstd.rlib", "std")]);
    let pin = |name: &str, bytes: &[u8]| Archive { url: leak(format!("https://example.test/{name}.tar.gz")), sha256: sha256(bytes) };
    let mut wasm_std = pin("std", &std);
    if wrong {
        wasm_std.sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
    }
    let pins = Pins { rustc: pin("rustc", &rustc), cargo: pin("cargo", &cargo), wasm_std };
    (Served(vec![(pins.rustc.url.to_string(), rustc), (pins.cargo.url.to_string(), cargo), (pins.wasm_std.url.to_string(), std)]), pins)
}

#[test]
fn every_host_has_its_pinned_archives() {
    for host in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin"] {
        let pins = rust::pins_for(host).unwrap_or_else(|| panic!("no pins for {host}"));
        assert!(pins.rustc.url.contains(&format!("rustc-{}-{host}.tar.gz", rust::RUST_VERSION)), "{host}");
        assert!(pins.cargo.url.contains(&format!("cargo-{}-{host}.tar.gz", rust::RUST_VERSION)), "{host}");
        for archive in [pins.rustc, pins.cargo, pins.wasm_std] {
            assert_eq!(archive.sha256.len(), 64);
        }
    }
    assert!(rust::pins_for("riscv64gc-unknown-linux-gnu").is_none());
}

#[test]
fn an_install_merges_the_components_and_writes_crabsims_guest() {
    let home = TempFolder::new("install-home");
    let (served, pins) = served(false);
    let mut steps = Vec::new();
    let toolchain = rust::install_into(&home.path, &pins, &served, &mut |step| {
        steps.push(step);
        true
    })
    .unwrap();
    let root = rust::Toolchain::folder(&home.path);
    assert_eq!(std::fs::read_to_string(root.join("sysroot/bin/cargo")).unwrap(), "cargo");
    assert!(root.join("sysroot/bin/rustc").is_file() && root.join("sysroot/lib/rustlib/wasm32-unknown-unknown/lib/libstd.rlib").is_file());
    assert!(!root.join("sysroot/manifest.in").exists(), "an installer's manifest isn't part of the sysroot");
    assert!(std::fs::read_to_string(toolchain.guest().join("Cargo.toml")).unwrap().contains("build = false"));
    assert!(toolchain.guest().join("src/lib.rs").is_file() && toolchain.guest().join("src/sys.rs").is_file());
    assert!(steps.iter().any(|step| step.starts_with("unpacking")), "{steps:?}");
    // Nothing of the staging is left.
    let left: Vec<String> = std::fs::read_dir(home.path.join("rust")).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, vec![format!("v{}", rust::INTERFACE_VERSION)]);
}

#[test]
fn an_archive_that_isnt_the_one_pinned_leaves_nothing_installed() {
    let home = TempFolder::new("wrong-home");
    let (served, pins) = served(true);
    let error = rust::install_into(&home.path, &pins, &served, &mut |_| true).unwrap_err();
    assert!(error.contains("isn't the file crabsim knows"), "{error}");
    assert!(rust::Toolchain::installed(&home.path).is_none());
    assert_eq!(std::fs::read_dir(home.path.join("rust")).unwrap().count(), 0, "the staging is removed");
}

#[test]
fn an_agent_is_refused_until_the_user_allows_rust_and_the_window_is_told() {
    let place = Place::new("not-allowed");
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "route by code", "doing": "writing a module" }));
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": "use crabsim_guest::*;\n" }));
    let user = place.open(Source::Cli);
    assert_eq!(user.rust_wanted(), None);
    let error = refused(&agent, "build_code", json!({ "path": "line.json" }));
    assert_eq!(error["kind"], "not_allowed", "{error}");
    assert!(error["message"].as_str().unwrap().contains("crabsim allow rust"), "{error}");
    assert!(user.rust_wanted().is_some(), "the window shows a card");
    // Only the user allows it.
    assert!(refused(&agent, "allow_rust", json!({}))["message"].as_str().is_some());
    let allowed = ok(&user, "allow_rust", json!({}));
    assert_eq!((allowed["installed"].as_bool(), allowed["version"].as_str()), (Some(false), Some(rust::RUST_VERSION)));
    assert_eq!(user.rust_wanted(), None);
    // Allowed for this folder alone: another folder's agent is still refused.
    let other_folder = TempFolder::new("other-folder");
    let mut settings = Settings::new(&other_folder.path, Source::Cli);
    settings.home = Some(place.home.path.clone());
    let other = Catalogue::open(settings).unwrap();
    ok(&other, "write_model", json!({ "path": "line.json", "text": LINE }));
    ok(&other, "write_code", json!({ "path": "line.json", "module": "m", "file": "src/lib.rs", "text": "" }));
    assert_eq!(refused(&other, "build_code", json!({ "path": "line.json" }))["kind"], "not_allowed");
}

#[test]
fn once_allowed_build_code_installs_from_the_pinned_archives() {
    let place = Place::new("allowed-install");
    let user = place.open(Source::Cli);
    ok(&user, "write_code", json!({ "path": "line.json", "module": "m", "file": "src/lib.rs", "text": "" }));
    ok(&user, "allow_rust", json!({ "for_good": true }));
    assert!(place.home.join("rust/allowed").is_file());
    // A failing download is said, and tried again by the next call.
    user.set_fetch(Arc::new(Served(Vec::new())));
    let error = refused(&user, "build_code", json!({ "path": "line.json" }));
    assert!(error["message"].as_str().unwrap().contains("installing Rust"), "{error}");
    assert!(rust::Toolchain::installed(&place.home.path).is_none());
}

/// An install of the Rust this checkout builds with, as crabsim's own would be.
#[cfg(unix)]
fn install_this_rust(home: &Path) -> bool {
    let Ok(output) = std::process::Command::new("rustc").args(["--print", "sysroot"]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return false };
    let sysroot = std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if !sysroot.join("lib/rustlib/wasm32-unknown-unknown").is_dir() || !sysroot.join("bin/cargo").is_file() {
        return false;
    }
    let root = rust::Toolchain::folder(home);
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&sysroot, root.join("sysroot")).unwrap();
    rust::finish(&root).unwrap();
    true
}

const ROUTING: &str = "use crabsim_guest::*;\n\nhook! {\n    /// Sends every MU on as the Station would.\n    fn pass(_call: Call, every: Int) -> Answer {\n        let _ = every;\n        Answer::Default\n    }\n}\n";

#[cfg(unix)]
#[test]
fn build_code_builds_a_models_module_offline_and_says_where_it_fails() {
    let place = Place::new("build");
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "route by code", "doing": "writing a module" }));
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": ROUTING }));
    let built = ok(&agent, "build_code", json!({ "path": "line.json" }));
    let module = &built["modules"][0];
    assert_eq!(module["built"], true, "{built}");
    assert_eq!(module["wasm"], "code/models/line/routing.wasm");
    assert_eq!(module["functions"], json!(["routing.pass(every: Int) -> Answer"]));
    assert!(place.folder.join("code/models/line/routing.wasm").is_file());
    let lock = std::fs::read_to_string(place.folder.join("code/models/line/routing/Cargo.lock")).unwrap();
    assert!(lock.contains("crabsim-guest") && !lock.contains("wasmtime"), "{lock}");

    // A hook naming it runs.
    let with_hook = LINE.replace(r#""process_time":"5"}"#, r#""process_time":"5","distribution":{"code":{"function":"routing.pass","with":{"every":2}},"default":"round_robin"}}"#);
    ok(&agent, "write_model", json!({ "path": "line.json", "text": with_hook, "overwrite": true }));
    let run = ok(&agent, "start_run", json!({ "model": "line.json", "length": "1h" }));
    assert!(run["run"].is_string());

    // A mistake comes back at its file and line, and a run refuses the module that doesn't build.
    ok(&agent, "edit_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "edits": [{ "old": "Answer::Default", "new": "Answer::Nothing" }] }));
    let broken = ok(&agent, "build_code", json!({ "path": "line.json", "module": "routing" }));
    let module = &broken["modules"][0];
    assert_eq!(module["built"], false);
    let error = module["problems"].as_array().unwrap().iter().find(|problem| problem["level"] == "error").unwrap();
    assert_eq!((error["file"].as_str(), error["line"].as_u64()), (Some("src/lib.rs"), Some(7)), "{broken}");
    // Its sources are newer than its `.wasm` now.
    let refused_run = refused(&agent, "start_run", json!({ "model": "line.json", "length": "1h" }));
    assert!(refused_run["message"].as_str().unwrap().contains("doesn't build: src/lib.rs:7"), "{refused_run}");

    // Fixed, the run builds it first.
    ok(&agent, "edit_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "edits": [{ "old": "Answer::Nothing", "new": "Answer::Default" }] }));
    let before = std::fs::metadata(place.folder.join("code/models/line/routing.wasm")).unwrap().modified().unwrap();
    ok(&agent, "start_run", json!({ "model": "line.json", "length": "1h" }));
    let after = std::fs::metadata(place.folder.join("code/models/line/routing.wasm")).unwrap().modified().unwrap();
    assert!(after > before, "the run built the module again");
    agent.wait_for_runs();
}

#[cfg(unix)]
#[test]
fn a_models_own_module_is_built_with_debug_information_to_stop_at_its_lines() {
    let place = Place::new("debug-build");
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "route by code", "doing": "debugging a module" }));
    let text = "use crabsim_guest::*;\n\nhook! {\n    /// Holds MUs only when told to.\n    fn pass(_call: Call, every: Int) -> Answer {\n        let twice = every * 2;\n        if twice > 100 { Answer::Hold } else { Answer::Default }\n    }\n}\n";
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "routing", "file": "src/lib.rs", "text": text }));
    ok(&agent, "build_code", json!({ "path": "line.json" }));
    let with_hook = LINE.replace(r#""process_time":"5"}"#, r#""process_time":"5","distribution":{"code":{"function":"routing.pass","with":{"every":2}},"default":"round_robin"}}"#);
    ok(&agent, "write_model", json!({ "path": "line.json", "text": with_hook, "overwrite": true }));
    // The release build it runs with has no debug information; the build for debugging has.
    assert!(!crabsim_code::Library::has_debug_information(&std::fs::read(place.folder.join("code/models/line/routing.wasm")).unwrap()));
    let stop = ok(&agent, "debug_start", json!({ "path": "line.json", "breakpoints": [{ "line": 7 }] }));
    assert_eq!(stop["line"]["at"], "src/lib.rs:7", "{stop}");
    assert!(stop["line"]["variables"].as_array().unwrap().contains(&json!("every: i64 = 2")), "{stop}");
    assert!(stop["line"]["variables"].as_array().unwrap().contains(&json!("twice: i64 = 4")), "{stop}");
    assert!(stop["line"]["source"].as_array().unwrap().iter().any(|line| line.as_str().unwrap().contains("let twice = every * 2;")), "{stop}");
    ok(&agent, "debug_stop", json!({}));
}

#[test]
fn a_stale_guest_in_an_existing_install_is_refreshed_before_building() {
    let home = TempFolder::new("stale-guest-home");
    let (served, pins) = served(false);
    let toolchain = rust::install_into(&home.path, &pins, &served, &mut |_| true).unwrap();

    // Simulate an existing install from before observers were added.
    let guest = toolchain.guest();
    std::fs::write(guest.join("Cargo.toml"), "[package]\nname = \"crabsim-guest\"\nversion = \"0.1.0\"\n").unwrap();
    std::fs::write(guest.join("src/lib.rs"), "pub const INTERFACE_VERSION: u32 = 1;\n").unwrap();
    std::fs::remove_file(guest.join("src/sys.rs")).unwrap();

    // Calling build refreshes guest/ before running cargo (even when cargo itself fails).
    let crate_folder = TempFolder::new("stale-guest-crate");
    let _ = rust::build(&toolchain, &crate_folder.path, "m");
    assert!(std::fs::read_to_string(guest.join("Cargo.toml")).unwrap().contains("build = false"));
    let lib = std::fs::read_to_string(guest.join("src/lib.rs")).unwrap();
    assert_eq!(lib, include_str!("../../guest/src/lib.rs"));
    assert!(lib.contains("INTERFACE_ADDITION") && lib.contains("CallKind::Changed"));
    assert_eq!(std::fs::read_to_string(guest.join("src/sys.rs")).unwrap(), include_str!("../../guest/src/sys.rs"));

    // Unchanged guest files are not rewritten, keeping their modification times intact.
    let older = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::File::options().write(true).open(guest.join("src/lib.rs")).unwrap().set_modified(older).unwrap();
    toolchain.sync_guest().unwrap();
    assert_eq!(std::fs::metadata(guest.join("src/lib.rs")).unwrap().modified().unwrap(), older);

    // install_into on an already-installed folder also refreshes a stale guest without downloading.
    std::fs::write(guest.join("src/lib.rs"), "pub const INTERFACE_VERSION: u32 = 1;\n").unwrap();
    rust::install_into(&home.path, &pins, &Served(Vec::new()), &mut |_| true).unwrap();
    assert_eq!(std::fs::read_to_string(guest.join("src/lib.rs")).unwrap(), include_str!("../../guest/src/lib.rs"));
}

#[cfg(unix)]
#[test]
fn build_code_refreshes_a_stale_guest_for_observers() {
    let place = Place::new("stale-guest-observers");
    if !install_this_rust(&place.home.path) {
        eprintln!("skipped: this checkout's Rust has no cargo or WebAssembly standard library");
        return;
    }
    let agent = place.open(Source::Mcp);
    ok(&agent, "claim_model", json!({ "path": "line.json", "goal": "observe state", "doing": "writing an observer" }));
    let guest_lib = rust::Toolchain::folder(&place.home.path).join("guest/src/lib.rs");
    std::fs::write(&guest_lib, "pub const INTERFACE_VERSION: u32 = 1;\n").unwrap();

    let text = "use crabsim_guest::*;\n\nhook! {\n    fn watch(call: Call, _change: Change<State>) {\n        let _ = matches!(call.kind, CallKind::Changed { .. });\n    }\n}\n";
    ok(&agent, "write_code", json!({ "path": "line.json", "module": "obs", "file": "src/lib.rs", "text": text }));
    let built = ok(&agent, "build_code", json!({ "path": "line.json" }));
    assert_eq!(built["modules"][0]["built"], true, "{built}");

    let with_observer = LINE.replace(r#""process_time":"5"}"#, r#""process_time":"5","on_change":{"state":{"function":"obs.watch","with":{}}}}"#);
    ok(&agent, "write_model", json!({ "path": "line.json", "text": with_observer, "overwrite": true }));
    let run = ok(&agent, "start_run", json!({ "model": "line.json", "length": "1h" }));
    assert!(run["run"].is_string(), "{run}");
    agent.wait_for_runs();
}
