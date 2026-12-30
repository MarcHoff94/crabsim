//! Installing agents from the ACP registry (spec issue 174, PR 3) into crabsim's own folder for
//! the user, through a fake fetch serving what the test built, so no network: a download checked
//! by its SHA-256 and unpacked, then run as the chat's agent; refusals that leave nothing behind;
//! the npm route's command and the package's program; the agent the user chose, kept.

use crabsim_chat::install::{self, Chosen, Fetch, Home, Installing, Progress};
use crabsim_chat::registry::{Registry, Route};
use crabsim_chat::{AgentCommand, Chat, Operations, Phase, Project, Setup};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Serves what the test put at each address, in pieces, as a download comes, counting what was asked.
#[derive(Default)]
struct FakeFetch {
    served: HashMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl FakeFetch {
    fn serving(mut self, url: &str, bytes: Vec<u8>) -> FakeFetch {
        self.served.insert(url.to_string(), bytes);
        self
    }
}

impl Fetch for FakeFetch {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        self.asked.lock().unwrap().push(url.to_string());
        let bytes = self.served.get(url).ok_or_else(|| format!("{url} answered 404"))?;
        let total = bytes.len() as u64;
        for (at, piece) in bytes.chunks(1024).enumerate() {
            into.write_all(piece).map_err(|error| error.to_string())?;
            if !progress(((at * 1024 + piece.len()) as u64).min(total), Some(total)) {
                return Err("cancelled".to_string());
            }
        }
        Ok(())
    }
}

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("crabsim-install-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A zip of `files`, each a path and its bytes.
fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, bytes) in files {
        writer.start_file(*path, zip::write::SimpleFileOptions::default().unix_permissions(0o755)).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A tar.gz of `files`.
fn tarred(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append_data(&mut header, path, *bytes).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

const PLATFORM: &str = "windows-x86_64";

/// A registry listing one agent, `fake`, at `version`, as a download for `PLATFORM`.
fn listing(version: &str, url: &str, sha256: &str, cmd: &str, args: &[String]) -> Registry {
    let entry = serde_json::json!({
        "id": "fake", "name": "Fake Agent", "version": version, "description": "Replays a recording", "license": "MIT",
        "distribution": { "binary": { PLATFORM: { "archive": url, "cmd": cmd, "args": args, "sha256": sha256 } } }
    });
    Registry::read(&serde_json::json!({ "version": "1.0.0", "agents": [entry] }).to_string()).unwrap()
}

fn fake_agent() -> Vec<u8> {
    std::fs::read(env!("CARGO_BIN_EXE_crabsim-fake-agent")).unwrap()
}

fn recording(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(name).display().to_string()
}

fn no_progress(_: Progress) -> bool {
    true
}

#[test]
fn a_checked_download_is_unpacked_recorded_chosen_and_runs_as_the_chats_agent() {
    let root = folder("download");
    let home = Home::new(&root);
    let program = format!("crabsim-fake-agent{}", std::env::consts::EXE_SUFFIX);
    let archive = zipped(&[(&format!("fake/{program}"), &fake_agent()), ("fake/README", b"a fake agent")]);
    let url = "https://example.test/fake-1.0.0.zip";
    let registry = listing("1.0.0", url, &sha256(&archive), &format!("./fake/{program}"), &[recording("first-turn.acp")]);
    let fetch = FakeFetch::default().serving(url, archive);

    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    assert_eq!(plan.fetches, [format!("Fake Agent 1.0.0 from {url}")]);
    let installed = install::install(&plan, &home, &fetch, &mut no_progress).unwrap();
    assert_eq!(installed.version, "1.0.0");
    assert!(installed.program.starts_with(root.join("agents").join("fake").join("1.0.0")));
    assert!(installed.program.is_file());
    let agents = home.agents();
    assert_eq!(agents.chosen, Some(Chosen::Registry("fake".to_string())));
    assert_eq!(agents.installed("fake"), Some(&installed));
    assert!(!root.join("downloads").join("fake-1.0.0").exists(), "the download is gone once unpacked");

    // The installed agent runs as the chat's agent.
    let models = folder("download-models");
    let command = home.agents().command().expect("an agent is chosen").unwrap();
    let mut chat = Chat::start(&command, Setup { project: Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: models }, mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: crabsim_catalogue::first_message(), profile: None }, Arc::new(|| {}), None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while *chat.conversation().phase() != Phase::Ready {
        assert!(Instant::now() < deadline, "the installed agent never opened its session: {:#?}", chat.conversation().entries());
        chat.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_download_whose_checksum_differs_is_refused_and_leaves_nothing() {
    let root = folder("checksum");
    let home = Home::new(&root);
    let archive = zipped(&[("agent.exe", b"not the agent the registry lists")]);
    let url = "https://example.test/fake.zip";
    let registry = listing("1.0.0", url, &sha256(b"what the registry lists"), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let refused = install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut no_progress).unwrap_err();
    assert!(refused.contains("checksum"), "{refused}");
    assert!(!root.join("agents").join("fake").exists());
    assert_eq!(home.agents().chosen, None);
    assert!(home.agents().installed.is_empty());
}

#[test]
fn an_archive_reaching_outside_its_folder_is_refused() {
    let root = folder("outside");
    let home = Home::new(&root);
    let archive = zipped(&[("../escaped.txt", b"out"), ("agent.exe", b"agent")]);
    let url = "https://example.test/outside.zip";
    let registry = listing("1.0.0", url, &sha256(&archive), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let refused = install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut no_progress).unwrap_err();
    assert!(refused.contains("a file reaching outside its folder (../escaped.txt)"), "{refused}");
    assert!(!root.join("agents").join("escaped.txt").exists());
    assert!(!root.join("agents").join("fake").join("escaped.txt").exists());
    assert!(!root.join("agents").join("fake").exists());
}

#[test]
fn a_tar_gz_and_a_bare_program_are_installed_too() {
    let root = folder("forms");
    let home = Home::new(&root);
    let archive = tarred(&[("pkg/bin/agent", b"#!/bin/sh\n"), ("pkg/share/notes.txt", b"notes")]);
    let url = "https://example.test/agent.tar.gz";
    let registry = listing("1.0.0", url, &sha256(&archive), "./pkg/bin/agent", &["acp".to_string()]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let installed = install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut no_progress).unwrap();
    assert_eq!(installed.program, root.join("agents/fake/1.0.0/pkg/bin/agent"));
    assert!(root.join("agents/fake/1.0.0/pkg/share/notes.txt").is_file());
    assert_eq!(installed.command().args, ["acp"]);

    let program = b"a program on its own".to_vec();
    let url = "https://example.test/download/?file=agent.exe";
    let registry = listing("2.0.0", url, &sha256(&program), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let installed = install::install(&plan, &home, &FakeFetch::default().serving(url, program.clone()), &mut no_progress).unwrap();
    assert_eq!(std::fs::read(&installed.program).unwrap(), program);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(std::fs::metadata(&installed.program).unwrap().permissions().mode() & 0o111, 0, "the program can be run");
    }
}

#[test]
fn installing_another_version_replaces_the_one_before() {
    let root = folder("update");
    let home = Home::new(&root);
    for version in ["1.0.0", "1.1.0"] {
        let archive = zipped(&[("agent.exe", version.as_bytes())]);
        let url = format!("https://example.test/agent-{version}.zip");
        let registry = listing(version, &url, &sha256(&archive), "./agent.exe", &[]);
        let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
        install::install(&plan, &home, &FakeFetch::default().serving(&url, archive), &mut no_progress).unwrap();
    }
    let agents = home.agents();
    assert_eq!(agents.installed.len(), 1);
    assert_eq!(agents.installed("fake").unwrap().version, "1.1.0");
    assert!(!root.join("agents/fake/1.0.0").exists(), "the version before is removed");
    assert_eq!(std::fs::read(root.join("agents/fake/1.1.0/agent.exe")).unwrap(), b"1.1.0");
}

#[test]
fn a_cancelled_install_leaves_nothing() {
    let root = folder("cancel");
    let home = Home::new(&root);
    // Bytes that don't compress, so the download comes in many pieces.
    let noise: Vec<u8> = (0..20_000u32).map(|at| (at.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let archive = zipped(&[("agent.exe", &noise)]);
    let url = "https://example.test/big.zip";
    let registry = listing("1.0.0", url, &sha256(&archive), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let mut told = Vec::new();
    let refused = install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut |progress: Progress| {
        told.push(progress.line());
        told.len() < 3
    })
    .unwrap_err();
    assert!(refused.contains("cancelled"), "{refused}");
    assert!(told[0].starts_with("Downloading Fake Agent 1.0.0"), "{told:?}");
    assert!(!root.join("agents").join("fake").exists());
    assert!(home.agents().installed.is_empty());
}

#[test]
fn an_npm_package_is_installed_by_crabsims_own_node_which_is_fetched_once() {
    let root = folder("npm");
    let home = Home::new(&root);
    let registry = Registry::read(include_str!("registry/registry.json")).unwrap();
    let codex = registry.get("codex-acp").unwrap();
    let plan = install::plan(codex, Some("windows-x86_64"), &home).unwrap();
    assert!(matches!(plan.route, Route::Npm(_)));
    assert_eq!(
        plan.fetches,
        [
            "Node.js 26.13.1 from https://nodejs.org/dist/v26.13.1/node-v26.13.1-win-x64.zip, once for every agent that runs on it".to_string(),
            "@agentclientprotocol/codex-acp 2.12.1 and the packages it needs, from npm's registry, through Node.js's npm, with their install scripts off".to_string(),
        ]
    );
    // Once crabsim has its Node.js, it isn't fetched again.
    std::fs::create_dir_all(root.join("node").join(install::NODE_VERSION)).unwrap();
    std::fs::write(root.join("node").join(install::NODE_VERSION).join("node.exe"), b"").unwrap();
    let plan = install::plan(codex, Some("windows-x86_64"), &home).unwrap();
    assert_eq!(plan.fetches.len(), 1, "{:?}", plan.fetches);

    // npm installs the package at its version, with install scripts off, into the agent's folder.
    let node = install::Node::at(&root.join("node").join(install::NODE_VERSION), true);
    let Route::Npm(npm) = &plan.route else { unreachable!() };
    let command = install::npm_install(&node, npm, Path::new("C:/into"));
    assert_eq!(command.program, node.program().display().to_string());
    assert_eq!(command.args[0], node.npm().display().to_string());
    for expected in ["install", "--ignore-scripts", "--no-audit", "--no-fund", "@agentclientprotocol/codex-acp@2.12.1"] {
        assert!(command.args.iter().any(|arg| arg == expected), "{expected} in {:?}", command.args);
    }
    assert!(command.args.windows(2).any(|pair| pair[0] == "--prefix" && pair[1] == "C:/into"), "{:?}", command.args);
}

#[test]
fn an_npm_packages_program_is_its_one_bin_or_the_one_named_after_it() {
    let prefix = folder("bins");
    let write = |package: &str, json: &str| {
        let dir = prefix.join("node_modules").join(package);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), json).unwrap();
    };
    write("@scope/one", r#"{"name":"@scope/one","bin":{"whatever":"dist/index.js"}}"#);
    write("@scope/many", r#"{"name":"@scope/many","bin":{"many":"bin/many.js","other":"bin/other.js"}}"#);
    write("plain", r#"{"name":"plain","bin":"cli.js"}"#);
    write("@scope/unclear", r#"{"name":"@scope/unclear","bin":{"a":"a.js","b":"b.js"}}"#);
    write("@scope/none", r#"{"name":"@scope/none"}"#);
    assert_eq!(install::bin_of(&prefix, "@scope/one").unwrap(), prefix.join("node_modules/@scope/one/dist/index.js"));
    assert_eq!(install::bin_of(&prefix, "@scope/many").unwrap(), prefix.join("node_modules/@scope/many/bin/many.js"));
    assert_eq!(install::bin_of(&prefix, "plain").unwrap(), prefix.join("node_modules/plain/cli.js"));
    assert!(install::bin_of(&prefix, "@scope/unclear").is_err());
    assert!(install::bin_of(&prefix, "@scope/none").is_err());
}

#[test]
fn an_agent_installed_through_npm_runs_on_crabsims_node_first_on_the_path() {
    // No drive letter: on Linux the `:` in one would split the PATH it is joined into.
    let node = PathBuf::from("/crabsim/node/26.13.1");
    let installed = install::Installed {
        id: "codex-acp".to_string(),
        name: "Codex".to_string(),
        version: "2.12.1".to_string(),
        dir: PathBuf::from("C:/crabsim/agents/codex-acp/2.12.1"),
        program: node.join("node.exe"),
        args: vec!["C:/crabsim/agents/codex-acp/2.12.1/node_modules/@agentclientprotocol/codex-acp/bin/codex-acp.js".to_string()],
        env: vec![("CODEX_FLAG".to_string(), "on".to_string())],
        node: Some(node.clone()),
    };
    let command = installed.command();
    assert_eq!(command.program, node.join("node.exe").display().to_string());
    assert!(command.env.contains(&("CODEX_FLAG".to_string(), "on".to_string())));
    let path = command.env.iter().find(|(key, _)| key == "PATH").map(|(_, value)| value.clone()).expect("PATH is set");
    assert_eq!(std::env::split_paths(&path).next(), Some(node));
}

#[test]
fn the_agent_the_user_chose_is_kept_for_them_and_an_unreadable_record_is_nothing_chosen() {
    let root = folder("chosen");
    Home::new(&root).choose(Chosen::Command(r#"npx -y "@scope/agent""#.to_string())).unwrap();
    let agents = Home::new(&root).agents();
    assert_eq!(agents.chosen, Some(Chosen::Command(r#"npx -y "@scope/agent""#.to_string())));
    assert_eq!(agents.command().unwrap().unwrap(), AgentCommand::parse(r#"npx -y "@scope/agent""#).unwrap());

    // An agent chosen from the registry but not installed gives no command.
    Home::new(&root).choose(Chosen::Registry("gone".to_string())).unwrap();
    assert!(Home::new(&root).agents().command().is_none());

    std::fs::write(root.join("agents.json"), "{ not json").unwrap();
    assert_eq!(Home::new(&root).agents().chosen, None);
}

#[test]
fn an_install_on_a_thread_of_its_own_tells_how_far_it_is_and_how_it_ended() {
    let root = folder("thread");
    let home = Home::new(&root);
    let archive = zipped(&[("agent.exe", &vec![1u8; 50_000])]);
    let url = "https://example.test/thread.zip";
    let registry = listing("1.0.0", url, &sha256(&archive), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let woken = Arc::new(AtomicUsize::new(0));
    let counted = woken.clone();
    let installing = Installing::start(plan, home.clone(), Arc::new(FakeFetch::default().serving(url, archive)), Arc::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
    }));
    let deadline = Instant::now() + Duration::from_secs(10);
    let outcome = loop {
        if let Some(outcome) = installing.outcome() {
            break outcome;
        }
        assert!(Instant::now() < deadline, "the install never ended");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(outcome.unwrap().version, "1.0.0");
    assert!(woken.load(Ordering::Relaxed) > 1, "the window is woken as it goes and when it ends");
}

#[test]
fn tidying_keeps_the_versions_installed_however_the_folder_is_written_and_removes_the_rest() {
    let root = folder("tidy");
    let home = Home::new(&root);
    let archive = zipped(&[("agent.exe", b"agent")]);
    let url = "https://example.test/tidy.zip";
    let registry = listing("1.0.0", url, &sha256(&archive), "./agent.exe", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut no_progress).unwrap();
    // What an interrupted install and an older crabsim left.
    std::fs::create_dir_all(root.join("agents/fake/1.1.0.partial")).unwrap();
    std::fs::create_dir_all(root.join("agents/fake/0.9.0")).unwrap();
    std::fs::create_dir_all(root.join("agents/gone/2.0.0")).unwrap();
    std::fs::create_dir_all(root.join("downloads")).unwrap();
    // The same folder written another way.
    let written_otherwise = root.join("..").join(root.file_name().unwrap());
    Home::new(&written_otherwise).tidy();
    assert!(root.join("agents/fake/1.0.0/agent.exe").is_file(), "the version installed stays");
    for gone in ["agents/fake/1.1.0.partial", "agents/fake/0.9.0", "agents/gone", "downloads"] {
        assert!(!root.join(gone).exists(), "{gone} is removed");
    }
}

#[test]
fn a_link_in_an_archive_leading_out_of_its_folder_is_refused() {
    let root = folder("link");
    let home = Home::new(&root);
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    builder.append_link(&mut link, "pkg/out", "../../..").unwrap();
    let mut file = tar::Header::new_gnu();
    file.set_size(3);
    file.set_mode(0o644);
    file.set_cksum();
    builder.append_data(&mut file, "pkg/out/escaped.txt", &b"out"[..]).unwrap();
    let archive = builder.into_inner().unwrap().finish().unwrap();
    let url = "https://example.test/link.tar.gz";
    let registry = listing("1.0.0", url, &sha256(&archive), "./pkg/agent", &[]);
    let plan = install::plan(registry.get("fake").unwrap(), Some(PLATFORM), &home).unwrap();
    let refused = install::install(&plan, &home, &FakeFetch::default().serving(url, archive), &mut no_progress).unwrap_err();
    assert!(refused.contains("a link reaching outside its folder (pkg/out)"), "{refused}");
    assert!(!root.join("agents").join("escaped.txt").exists());
    assert!(!root.join("agents").join("fake").exists());
}
