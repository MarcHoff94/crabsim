//! Installing agents from the ACP registry (spec issue 174, PR 3), into crabsim's own folder for
//! the user, with the user's consent: a download checked by its SHA-256, unpacked, or an npm
//! package installed by the npm of a Node.js runtime crabsim fetches once, pinned here with its
//! checksums, as ADR 0030 plans a pinned Rust. Each agent stays at the version installed until the
//! user installs another, and `agents.json` there keeps which agent the user chose, so it is the
//! user's choice rather than a models folder's. Fetching is the window's (`Fetch`), so this crate
//! needs no network.
//!
//! The folder: `agents.json`, `node/<version>/`, `agents/<id>/<version>/`, and `downloads/` while
//! something downloads. Nothing is left of an install that failed or was cancelled.

use crate::link::{AgentCommand, Waker};
use crate::registry::{Archive, Listed, Npm, Route};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The Node.js runtime crabsim fetches for agents that come as npm packages: the LTS release of
/// 2026-11-10, with each archive's SHA-256 from nodejs.org's `SHASUMS256.txt`, so the checksum a
/// download is checked against comes with crabsim, not with the download.
pub const NODE_VERSION: &str = "26.13.1";

const NODE_ARCHIVES: [(&str, &str, &str); 6] = [
    ("windows-x86_64", "node-v26.13.1-win-x64.zip", "e2edda75bfb089654705cf65a13b58933bfd5f57148e8ebda916f58a2474f1f7"),
    ("windows-aarch64", "node-v26.13.1-win-arm64.zip", "181ebe431b90787113a9e4fc80d38ce86d37888a353a0386de44d2872e48cb97"),
    ("darwin-x86_64", "node-v26.13.1-darwin-x64.tar.gz", "82bb96078a24ca50b9c9a38f2379e6be6d87171fcd400fc14c8934b3bce96e2f"),
    ("darwin-aarch64", "node-v26.13.1-darwin-arm64.tar.gz", "aec2514ea1ceb2ba52455e9ec65986f6749a06dd759e5db2a72e6889668c9735"),
    ("linux-x86_64", "node-v26.13.1-linux-x64.tar.gz", "518674de2b621728a5e4486f5fb3b7d2900bb3cc4aa97969edaa463db99f9778"),
    ("linux-aarch64", "node-v26.13.1-linux-arm64.tar.gz", "80a330b35415382878df18d41afbd106ea89bfb3be0087d6608e289a14c5cc7d"),
];

/// Node.js's archive for a platform, with where it is and its checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeArchive {
    pub url: String,
    pub sha256: String,
    pub archive: Archive,
    /// Whether it is laid out as on Windows, `node.exe` and `node_modules` at its top, rather than
    /// `bin/node` and `lib/node_modules`.
    pub windows: bool,
}

/// Node.js's archive for `platform`, named as the registry names platforms, if crabsim has one.
pub fn node_for(platform: &str) -> Option<NodeArchive> {
    let (_, file, sha256) = NODE_ARCHIVES.iter().find(|(named, _, _)| *named == platform)?;
    Some(NodeArchive { url: format!("https://nodejs.org/dist/v{NODE_VERSION}/{file}"), sha256: sha256.to_string(), archive: Archive::of(file), windows: platform.starts_with("windows") })
}

/// A Node.js runtime unpacked in a folder.
#[derive(Debug, Clone)]
pub struct Node {
    dir: PathBuf,
    windows: bool,
}

impl Node {
    pub fn at(dir: &Path, windows: bool) -> Node {
        Node { dir: dir.to_path_buf(), windows }
    }

    pub fn program(&self) -> PathBuf {
        if self.windows { self.dir.join("node.exe") } else { self.dir.join("bin").join("node") }
    }

    /// npm's own script, which Node runs.
    pub fn npm(&self) -> PathBuf {
        let modules = if self.windows { self.dir.join("node_modules") } else { self.dir.join("lib").join("node_modules") };
        modules.join("npm").join("bin").join("npm-cli.js")
    }

    /// The folder put first on an agent's PATH, so what it starts finds this Node.js.
    pub fn bin_dir(&self) -> PathBuf {
        if self.windows { self.dir.clone() } else { self.dir.join("bin") }
    }
}

/// How the window fetches what an address serves: over HTTPS in the window, from what a test
/// built in tests.
pub trait Fetch: Send + Sync {
    /// Writes what `url` serves into `into`, telling `progress` how much came, of how much if
    /// known, and stopping when it says to.
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String>;
}

/// What `url` serves, as text.
pub fn fetch_text(fetch: &dyn Fetch, url: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    fetch.fetch(url, &mut bytes, &mut |_, _| true)?;
    String::from_utf8(bytes).map_err(|_| format!("{url} didn't answer with text"))
}

/// How far a job is, such as "Downloading Node.js 26.13.1: 12.3 of 41.2 MB".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub step: String,
    pub done: u64,
    pub total: Option<u64>,
}

impl Progress {
    fn step(step: impl Into<String>) -> Progress {
        Progress { step: step.into(), done: 0, total: None }
    }

    pub fn line(&self) -> String {
        let megabytes = |bytes: u64| format!("{:.1} MB", bytes as f64 / 1_000_000.0);
        match self.total {
            Some(total) if total > 0 => format!("{}: {} of {}", self.step, megabytes(self.done), megabytes(total)),
            _ if self.done > 0 => format!("{}: {}", self.step, megabytes(self.done)),
            _ => self.step.clone(),
        }
    }
}

/// The agent the user chose for the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// One installed from the registry, by its id.
    Registry(String),
    /// One given as a command line, which the registry doesn't list.
    Command(String),
}

/// An agent installed from the registry, and how it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Its folder.
    pub dir: PathBuf,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// crabsim's Node.js folder put first on its PATH, for one that runs on Node.js.
    pub node: Option<PathBuf>,
}

impl Installed {
    pub fn command(&self) -> AgentCommand {
        let mut env = self.env.clone();
        if let Some(node) = &self.node {
            let others = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
            if let Ok(path) = std::env::join_paths(std::iter::once(node.clone()).chain(others)) {
                env.push(("PATH".to_string(), path.to_string_lossy().into_owned()));
            }
        }
        AgentCommand { program: self.program.display().to_string(), args: self.args.clone(), env }
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "version": self.version,
            "dir": self.dir, "program": self.program, "args": self.args,
            "env": self.env.iter().map(|(key, value)| (key.clone(), Value::from(value.clone()))).collect::<serde_json::Map<_, _>>(),
            "node": self.node,
        })
    }

    fn read(value: &Value) -> Option<Installed> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Some(Installed {
            id: text("id")?,
            name: text("name")?,
            version: text("version")?,
            dir: text("dir")?.into(),
            program: text("program")?.into(),
            args: value["args"].as_array()?.iter().filter_map(|arg| arg.as_str().map(str::to_string)).collect(),
            env: value["env"].as_object().map(|env| env.iter().filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_string()))).collect()).unwrap_or_default(),
            node: text("node").map(PathBuf::from),
        })
    }
}

/// What the user chose and installed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Agents {
    pub chosen: Option<Chosen>,
    pub installed: Vec<Installed>,
}

impl Agents {
    pub fn installed(&self, id: &str) -> Option<&Installed> {
        self.installed.iter().find(|installed| installed.id == id)
    }

    /// The chosen agent's command: none while nothing is chosen or the agent chosen isn't
    /// installed, and why a command chosen can't be read.
    pub fn command(&self) -> Option<Result<AgentCommand, String>> {
        match self.chosen.as_ref()? {
            Chosen::Registry(id) => Some(Ok(self.installed(id)?.command())),
            Chosen::Command(line) => Some(AgentCommand::parse(line)),
        }
    }
}

/// crabsim's own folder for the user's agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    root: PathBuf,
}

const RECORD: &str = "agents.json";

impl Home {
    pub fn new(root: &Path) -> Home {
        Home { root: root.to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the user chose and installed; nothing if the record is missing or can't be read.
    pub fn agents(&self) -> Agents {
        let Ok(text) = std::fs::read_to_string(self.root.join(RECORD)) else { return Agents::default() };
        let Ok(value) = serde_json::from_str::<Value>(&text) else { return Agents::default() };
        let chosen = match (value["chosen"]["registry"].as_str(), value["chosen"]["command"].as_str()) {
            (Some(id), _) => Some(Chosen::Registry(id.to_string())),
            (None, Some(line)) => Some(Chosen::Command(line.to_string())),
            _ => None,
        };
        Agents { chosen, installed: value["installed"].as_array().map(|installed| installed.iter().filter_map(Installed::read).collect()).unwrap_or_default() }
    }

    /// Keeps the agent the user chose.
    pub fn choose(&self, chosen: Chosen) -> Result<(), String> {
        let mut agents = self.agents();
        agents.chosen = Some(chosen);
        self.write(&agents)
    }

    fn write(&self, agents: &Agents) -> Result<(), String> {
        let chosen = match &agents.chosen {
            Some(Chosen::Registry(id)) => json!({ "registry": id }),
            Some(Chosen::Command(line)) => json!({ "command": line }),
            None => Value::Null,
        };
        let value = json!({ "chosen": chosen, "installed": agents.installed.iter().map(Installed::to_json).collect::<Vec<_>>() });
        let text = serde_json::to_string_pretty(&value).expect("JSON writes");
        let written = std::fs::create_dir_all(&self.root).and_then(|()| {
            let partial = self.root.join(format!("{RECORD}.partial"));
            std::fs::write(&partial, text)?;
            std::fs::rename(&partial, self.root.join(RECORD))
        });
        written.map_err(|error| format!("crabsim couldn't keep the agent chosen in {}: {error}", self.root.display()))
    }

    fn node_dir(&self) -> PathBuf {
        self.root.join("node").join(NODE_VERSION)
    }

    fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Removes what an install interrupted left, and agents' versions no longer installed.
    pub fn tidy(&self) {
        let _ = std::fs::remove_dir_all(self.downloads());
        let agents = self.agents();
        let Ok(ids) = std::fs::read_dir(self.root.join("agents")) else { return };
        for id in ids.flatten() {
            let Ok(versions) = std::fs::read_dir(id.path()) else { continue };
            let named = id.file_name().to_string_lossy().into_owned();
            for version in versions.flatten() {
                // By the agent's id and version, which the folders are named by, rather than by
                // the whole path, which could be written another way for the same folder.
                let kept = version.file_name().to_string_lossy().into_owned();
                if !agents.installed.iter().any(|installed| installed.id == named && installed.version == kept) {
                    let _ = std::fs::remove_dir_all(version.path());
                }
            }
            let _ = std::fs::remove_dir(id.path());
        }
    }
}

/// What installing an agent would do, for the user's consent: what it fetches, from where, into
/// which folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub route: Route,
    /// Each thing fetched, worded.
    pub fetches: Vec<String>,
    /// The folder the agent goes into.
    pub into: PathBuf,
    /// Node.js, when crabsim doesn't have it yet.
    node: Option<NodeArchive>,
    windows: bool,
}

/// What installing `listed` on `platform` into `home` would do, or why it can't be installed.
pub fn plan(listed: &Listed, platform: Option<&str>, home: &Home) -> Result<Plan, String> {
    let route = listed.route(platform)?;
    let windows = platform.is_some_and(|platform| platform.starts_with("windows"));
    let mut fetches = Vec::new();
    let mut node = None;
    match &route {
        Route::Download(download) => fetches.push(format!("{} {} from {}", listed.name, listed.version, download.url)),
        Route::Npm(npm) => {
            let archive = platform.and_then(node_for).ok_or("crabsim has no Node.js for this platform")?;
            if !Node::at(&home.node_dir(), archive.windows).program().is_file() {
                fetches.push(format!("Node.js {NODE_VERSION} from {}, once for every agent that runs on it", archive.url));
                node = Some(archive);
            }
            fetches.push(format!("{} {} and the packages it needs, from npm's registry, through Node.js's npm, with their install scripts off", npm.package, npm.version));
        }
    }
    Ok(Plan {
        id: listed.id.clone(),
        name: listed.name.clone(),
        version: listed.version.clone(),
        license: listed.license.clone(),
        route,
        fetches,
        into: home.root.join("agents").join(&listed.id).join(&listed.version),
        node,
        windows,
    })
}

/// The words of a cancelled install.
const CANCELLED: &str = "The install was cancelled.";

/// Installs what `plan` says into `home`, telling `report` how far it is, and stopping, with
/// nothing left behind, when it says to. Once installed, the agent is recorded and chosen, and its
/// version before is removed.
pub fn install(plan: &Plan, home: &Home, fetch: &dyn Fetch, report: &mut dyn FnMut(Progress) -> bool) -> Result<Installed, String> {
    let staging = plan.into.with_file_name(format!("{}.partial", plan.version));
    let _ = std::fs::remove_dir_all(&staging);
    let installed = install_into(plan, home, fetch, report, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_dir(home.downloads());
    let installed = match installed {
        Ok(installed) => installed,
        Err(why) => {
            if let Some(id_dir) = plan.into.parent() {
                let _ = std::fs::remove_dir(id_dir);
            }
            return Err(why);
        }
    };
    let mut agents = home.agents();
    agents.installed.retain(|other| other.id != installed.id);
    agents.installed.push(installed.clone());
    agents.chosen = Some(Chosen::Registry(installed.id.clone()));
    home.write(&agents)?;
    if let Ok(versions) = std::fs::read_dir(plan.into.parent().expect("an agent's folder is in agents")) {
        for version in versions.flatten() {
            if version.path() != installed.dir {
                let _ = std::fs::remove_dir_all(version.path());
            }
        }
    }
    Ok(installed)
}

fn install_into(plan: &Plan, home: &Home, fetch: &dyn Fetch, report: &mut dyn FnMut(Progress) -> bool, staging: &Path) -> Result<Installed, String> {
    fn io(what: &'static str) -> impl Fn(std::io::Error) -> String {
        move |error| format!("crabsim couldn't {what}: {error}")
    }
    if let Some(node) = &plan.node {
        let what = format!("Node.js {NODE_VERSION}");
        let file = home.downloads().join(format!("node-{NODE_VERSION}"));
        fetch_checked(fetch, &node.url, &node.sha256, &file, &what, "crabsim has for it", report)?;
        let dir = home.node_dir();
        let unpacking = dir.with_file_name(format!("{NODE_VERSION}.partial"));
        let _ = std::fs::remove_dir_all(&unpacking);
        go_on(report, Progress::step(format!("Unpacking {what}")))?;
        let unpacked = unpack(&file, node.archive, &unpacking, true).and_then(|()| std::fs::rename(&unpacking, &dir).map_err(io("put Node.js in its folder")));
        let _ = std::fs::remove_file(&file);
        if unpacked.is_err() {
            let _ = std::fs::remove_dir_all(&unpacking);
        }
        unpacked?;
    }
    std::fs::create_dir_all(staging).map_err(io("make the agent's folder"))?;
    let what = format!("{} {}", plan.name, plan.version);
    let mut installed = Installed { id: plan.id.clone(), name: plan.name.clone(), version: plan.version.clone(), dir: plan.into.clone(), program: PathBuf::new(), args: Vec::new(), env: Vec::new(), node: None };
    match &plan.route {
        Route::Download(download) => {
            let file = home.downloads().join(format!("{}-{}", plan.id, plan.version));
            fetch_checked(fetch, &download.url, &download.sha256, &file, &what, "the registry gives", report)?;
            go_on(report, Progress::step(format!("Unpacking {what}")))?;
            let program: PathBuf = download.program.iter().collect();
            let unpacked = match download.archive {
                Archive::Program => std::fs::create_dir_all(staging.join(&program).parent().expect("a program has a folder"))
                    .and_then(|()| std::fs::copy(&file, staging.join(&program)).map(|_| ()))
                    .map_err(io("put the agent in its folder")),
                archive => unpack(&file, archive, staging, false),
            };
            let _ = std::fs::remove_file(&file);
            unpacked?;
            if !staging.join(&program).is_file() {
                return Err(format!("{what}'s download has no {}, the program the registry names.", program.display()));
            }
            runnable(&staging.join(&program));
            installed.program = plan.into.join(&program);
            installed.args = download.args.clone();
            installed.env = download.env.clone();
        }
        Route::Npm(npm) => {
            let node = Node::at(&home.node_dir(), plan.windows);
            run_npm(&npm_install(&node, npm, staging), staging, &format!("Installing {} {} through npm", npm.package, npm.version), report)?;
            let bin = bin_of(staging, &npm.package)?;
            let inside = bin.strip_prefix(staging).expect("a package's program is in its folder").to_path_buf();
            installed.program = node.program();
            installed.args = std::iter::once(plan.into.join(inside).display().to_string()).chain(npm.args.iter().cloned()).collect();
            installed.env = npm.env.clone();
            installed.node = Some(node.bin_dir());
        }
    }
    // The agent whose chat ended for this install may still be ending, and Windows keeps the files of
    // a running program.
    crate::link::wait_for_ended_agents();
    let _ = std::fs::remove_dir_all(&plan.into);
    std::fs::rename(staging, &plan.into).map_err(io("put the agent in its folder"))?;
    Ok(installed)
}

fn go_on(report: &mut dyn FnMut(Progress) -> bool, progress: Progress) -> Result<(), String> {
    if report(progress) { Ok(()) } else { Err(CANCELLED.to_string()) }
}

/// Fetches `url` into `file`, checking it against `sha256`, which `whose` words the source of.
/// Nothing is left of a download that fails, is cancelled or doesn't match.
pub fn fetch_checked(fetch: &dyn Fetch, url: &str, sha256: &str, file: &Path, what: &str, whose: &str, report: &mut dyn FnMut(Progress) -> bool) -> Result<(), String> {
    std::fs::create_dir_all(file.parent().expect("a download has a folder")).map_err(|error| format!("crabsim couldn't make its downloads folder: {error}"))?;
    let mut writer = Hashing { file: std::fs::File::create(file).map_err(|error| format!("crabsim couldn't save the download: {error}"))?, hasher: Sha256::new() };
    let step = format!("Downloading {what}");
    let mut cancelled = false;
    let fetched = fetch.fetch(url, &mut writer, &mut |done, total| {
        let go = report(Progress { step: step.clone(), done, total });
        cancelled |= !go;
        go
    });
    let got: String = writer.hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    drop(writer.file);
    let checked = if cancelled {
        Err(CANCELLED.to_string())
    } else if let Err(error) = fetched {
        Err(format!("{what} couldn't be downloaded from {url}: {error}"))
    } else if got != sha256.to_ascii_lowercase() {
        Err(format!("{what}'s download doesn't match the checksum {whose} (its SHA-256 is {got}, not {sha256}), so crabsim didn't install it."))
    } else {
        Ok(())
    };
    if checked.is_err() {
        let _ = std::fs::remove_file(file);
    }
    checked
}

struct Hashing {
    file: std::fs::File,
    hasher: Sha256,
}

impl Write for Hashing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.hasher.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// A path inside an archive as parts, without its top folder if `strip`, or why it reaches
/// outside the folder it is unpacked into.
fn inside(name: &str, strip: bool) -> Result<Option<PathBuf>, String> {
    let outside = || format!("The archive has a file reaching outside its folder ({name}), so crabsim didn't unpack it.");
    if name.starts_with(['/', '\\']) || name.contains(':') {
        return Err(outside());
    }
    let mut parts: Vec<&str> = name.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".").collect();
    if parts.contains(&"..") {
        return Err(outside());
    }
    if strip && !parts.is_empty() {
        parts.remove(0);
    }
    Ok((!parts.is_empty()).then(|| parts.iter().collect()))
}

/// Whether a folder about to be written into is still inside `root`, which a link in the
/// archive could have led out of.
fn still_inside(root: &Path, dir: &Path) -> Result<(), String> {
    let (Ok(root), Ok(dir)) = (root.canonicalize(), dir.canonicalize()) else { return Err("crabsim couldn't find where it unpacks".to_string()) };
    if dir.starts_with(&root) { Ok(()) } else { Err("The archive has a link reaching outside its folder, so crabsim didn't unpack it.".to_string()) }
}

/// Unpacks `file`, a zip or tar archive, into `into`, without each path's top folder if `strip`.
fn unpack(file: &Path, archive: Archive, into: &Path, strip: bool) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|error| format!("crabsim couldn't make a folder to unpack into: {error}"))?;
    let open = || std::fs::File::open(file).map_err(|error| format!("crabsim couldn't open the download: {error}"));
    let broken = |error: &dyn std::fmt::Display| format!("The download can't be unpacked: {error}");
    match archive {
        Archive::Zip => {
            let mut zip = zip::ZipArchive::new(open()?).map_err(|error| broken(&error))?;
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).map_err(|error| broken(&error))?;
                let name = entry.name().map_err(|error| broken(&error))?.into_owned();
                let Some(path) = inside(&name, strip)? else { continue };
                let target = into.join(path);
                if entry.is_dir() {
                    std::fs::create_dir_all(&target).map_err(|error| broken(&error))?;
                    continue;
                }
                let folder = target.parent().expect("a file has a folder");
                std::fs::create_dir_all(folder).map_err(|error| broken(&error))?;
                still_inside(into, folder)?;
                let mut out = std::fs::File::create(&target).map_err(|error| broken(&error))?;
                std::io::copy(&mut entry, &mut out).map_err(|error| broken(&error))?;
                #[cfg(unix)]
                if let Some(mode) = entry.unix_mode() {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode & 0o777));
                }
            }
            Ok(())
        }
        Archive::TarGz => untar(flate2::read::GzDecoder::new(open()?), into, strip),
        Archive::TarBz2 => untar(bzip2::read::BzDecoder::new(open()?), into, strip),
        Archive::Program => unreachable!("a program on its own isn't unpacked"),
    }
}

fn untar(reader: impl Read, into: &Path, strip: bool) -> Result<(), String> {
    let broken = |error: std::io::Error| format!("The download can't be unpacked: {error}");
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let name = entry.path().map_err(broken)?.to_string_lossy().into_owned();
        let Some(path) = inside(&name, strip)? else { continue };
        if let Ok(Some(link)) = entry.link_name() {
            // A link may point only within the archive's folder, as Node.js's `bin/npm` does.
            let mut depth = path.components().count() as i64 - 1;
            let link = link.to_string_lossy().into_owned();
            if link.starts_with(['/', '\\']) || link.contains(':') {
                return Err(format!("The archive has a link reaching outside its folder ({name}), so crabsim didn't unpack it."));
            }
            for part in link.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".") {
                depth += if part == ".." { -1 } else { 1 };
                if depth < 0 {
                    return Err(format!("The archive has a link reaching outside its folder ({name}), so crabsim didn't unpack it."));
                }
            }
        }
        let target = into.join(&path);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&target).map_err(broken)?;
            continue;
        }
        let folder = target.parent().expect("a file has a folder");
        std::fs::create_dir_all(folder).map_err(broken)?;
        still_inside(into, folder)?;
        entry.unpack(&target).map_err(broken)?;
    }
    Ok(())
}

/// Lets the program run, where the archive didn't say it may.
fn runnable(program: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(program) {
            let mode = metadata.permissions().mode();
            let _ = std::fs::set_permissions(program, std::fs::Permissions::from_mode(mode | 0o755));
        }
    }
    #[cfg(not(unix))]
    let _ = program;
}

/// npm's command installing `npm`'s package at its version into `prefix`, with install scripts
/// off, as ADR 0030 has crabsim's builds run none: none of the registry's npm agents had any on
/// 2026-11-30.
pub fn npm_install(node: &Node, npm: &Npm, prefix: &Path) -> AgentCommand {
    let args = [
        node.npm().display().to_string(),
        "install".to_string(),
        "--prefix".to_string(),
        prefix.display().to_string(),
        "--ignore-scripts".to_string(),
        "--no-audit".to_string(),
        "--no-fund".to_string(),
        "--update-notifier=false".to_string(),
        "--loglevel=error".to_string(),
        format!("{}@{}", npm.package, npm.version),
    ];
    let path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).unwrap_or_default();
    let env = std::env::join_paths(std::iter::once(node.bin_dir()).chain(path)).map(|path| vec![("PATH".to_string(), path.to_string_lossy().into_owned())]).unwrap_or_default();
    AgentCommand { program: node.program().display().to_string(), args: args.to_vec(), env }
}

/// Runs npm, asking `report` every tenth of a second whether to go on, and ending it if not.
fn run_npm(command: &AgentCommand, cwd: &Path, step: &str, report: &mut dyn FnMut(Progress) -> bool) -> Result<(), String> {
    let mut process = std::process::Command::new(&command.program);
    process.args(&command.args).envs(command.env.iter().map(|(key, value)| (key, value))).current_dir(cwd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window of its own.
        process.creation_flags(0x0800_0000);
    }
    let mut child = process.spawn().map_err(|error| format!("crabsim couldn't start npm: {error}"))?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let said = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| format!("crabsim lost npm: {error}"))? {
            break status;
        }
        if !report(Progress::step(step)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let said = said.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let last: Vec<&str> = said.lines().filter(|line| !line.trim().is_empty()).collect();
    let last = last[last.len().saturating_sub(8)..].join("\n");
    Err(format!("npm couldn't install it ({}):\n{last}", crate::link::worded(status)))
}

/// The program an npm package installed in `prefix` runs, as `npx` picks it: its one program, or
/// the one named as the package is without its scope.
pub fn bin_of(prefix: &Path, package: &str) -> Result<PathBuf, String> {
    let dir = prefix.join("node_modules").join(package);
    let text = std::fs::read_to_string(dir.join("package.json")).map_err(|error| format!("npm left no {package} to run: {error}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|_| format!("{package}'s package.json can't be read"))?;
    let unscoped = package.rsplit('/').next().unwrap_or(package);
    let relative = match &json["bin"] {
        Value::String(path) => path.clone(),
        Value::Object(bins) if bins.len() == 1 => bins.values().next().and_then(Value::as_str).unwrap_or_default().to_string(),
        Value::Object(bins) => bins.get(unscoped).and_then(Value::as_str).ok_or_else(|| format!("{package} has several programs and none named {unscoped}, so crabsim can't tell which to run"))?.to_string(),
        _ => return Err(format!("{package} names no program to run")),
    };
    Ok(dir.join(relative))
}

/// How far a job is, and how it ended once it has.
type JobState<T> = (Option<Progress>, Option<Result<T, String>>);

/// A job on a thread of its own, such as an install or reading the registry: how far it is, how
/// it ended, and a way to cancel it. It wakes the window as its progress changes and as it ends.
pub struct Job<T> {
    shared: Arc<Mutex<JobState<T>>>,
    cancelled: Arc<AtomicBool>,
}

impl<T: Clone + Send + 'static> Job<T> {
    pub fn spawn(waker: Waker, work: impl FnOnce(&mut dyn FnMut(Progress) -> bool) -> Result<T, String> + Send + 'static) -> Job<T> {
        let shared = Arc::new(Mutex::new((None, None)));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (told, stop) = (shared.clone(), cancelled.clone());
        std::thread::spawn(move || {
            let mut report = |progress: Progress| {
                let mut state = told.lock().expect("never poisoned");
                if state.0.as_ref() != Some(&progress) {
                    state.0 = Some(progress);
                    drop(state);
                    waker();
                }
                !stop.load(Ordering::Relaxed)
            };
            let outcome = work(&mut report);
            told.lock().expect("never poisoned").1 = Some(outcome);
            waker();
        });
        Job { shared, cancelled }
    }

    pub fn progress(&self) -> Option<Progress> {
        self.shared.lock().expect("never poisoned").0.clone()
    }

    /// How it ended, once it has.
    pub fn outcome(&self) -> Option<Result<T, String>> {
        self.shared.lock().expect("never poisoned").1.clone()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// An install on a thread of its own.
pub type Installing = Job<Installed>;

impl Job<Installed> {
    pub fn start(plan: Plan, home: Home, fetch: Arc<dyn Fetch>, waker: Waker) -> Installing {
        Job::spawn(waker, move |report| install(&plan, &home, fetch.as_ref(), report))
    }
}
