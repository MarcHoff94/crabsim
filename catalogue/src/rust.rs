//! The Rust crabsim builds code modules with (spec issue 156, PR 3b-2): Rust 1.99.1's `rustc`,
//! `cargo` and WebAssembly standard library, downloaded from static.rust-lang.org as the archives
//! pinned here by their SHA-256, unpacked into crabsim's own folder for the interface version,
//! without rustup. Only the user allows the install, for one models folder or for good
//! (`allow_rust`, `crabsim allow rust`, or the window's card); an agent's `build_code` asks for
//! it and waits for it. A module builds against crabsim's own copy of `crabsim-guest`, offline,
//! locked, with no build scripts, the module's `Cargo.toml` and `Cargo.lock` written by crabsim.

use crate::error::{ErrorKind, OperationError};
use crabsim_model::TreeFolder;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The Rust release crabsim builds with.
pub const RUST_VERSION: &str = "1.99.1";

/// The interface version code is built for, which names the install's folder.
pub const INTERFACE_VERSION: u32 = crabsim_code::INTERFACE_VERSION;

/// How long `build_code` waits for an install before asking to be called again.
pub const INSTALL_WAIT: Duration = Duration::from_secs(120);

/// How long one module's build may take.
const BUILD_MOST: Duration = Duration::from_secs(300);

/// The most problems a build reports for a module.
const PROBLEMS_MOST: usize = 50;

/// One archive to download, checked by its SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Archive {
    pub url: &'static str,
    pub sha256: &'static str,
}

/// What an install fetches: the compiler and cargo for the computer crabsim runs on, and the
/// standard library for WebAssembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pins {
    pub rustc: Archive,
    pub cargo: Archive,
    pub wasm_std: Archive,
}

impl Pins {
    fn archives(&self) -> [(&'static str, Archive); 3] {
        [("the compiler", self.rustc), ("cargo", self.cargo), ("the WebAssembly standard library", self.wasm_std)]
    }
}

macro_rules! archive {
    ($file:literal, $sha:literal) => {
        Archive { url: concat!("https://static.rust-lang.org/dist/2026-10-15/", $file), sha256: $sha }
    };
}

const WASM_STD: Archive = archive!("rust-std-1.99.1-wasm32-unknown-unknown.tar.gz", "fdc80d2da1effc88df0bae8503ad117d268a4854afb14a8e31fd1ef6df0aad17");

/// Rust 1.99.1's archives by host, from its channel manifest.
const HOSTS: [(&str, Archive, Archive); 6] = [
    (
        "x86_64-pc-windows-msvc",
        archive!("rustc-1.99.1-x86_64-pc-windows-msvc.tar.gz", "4e211ed2047e7890a8aea79fc8a88922d4c0e87a325349323d56c958d8da5d3a"),
        archive!("cargo-1.99.1-x86_64-pc-windows-msvc.tar.gz", "bbf6e9295b69c9de8f2610e3e5bb90217d23826b7f2adac698262663a58ad899"),
    ),
    (
        "aarch64-pc-windows-msvc",
        archive!("rustc-1.99.1-aarch64-pc-windows-msvc.tar.gz", "52cb2f80a5afcd286533644cd2a18bf9ffb1da6fbb21e9cbe121ea40312a2c1b"),
        archive!("cargo-1.99.1-aarch64-pc-windows-msvc.tar.gz", "921930928e476bb61b4ec2b5e1b16cf09eebcd7e97f9bdeac821239b5ba19d10"),
    ),
    (
        "x86_64-unknown-linux-gnu",
        archive!("rustc-1.99.1-x86_64-unknown-linux-gnu.tar.gz", "85e7c0e6f21636f714e2a42966011364a6cc56b6548126d32144d6ba90904966"),
        archive!("cargo-1.99.1-x86_64-unknown-linux-gnu.tar.gz", "47babc028247e26577f8a1bf390b11f447ad9b7ab93f5c9a0dda078935fc149b"),
    ),
    (
        "aarch64-unknown-linux-gnu",
        archive!("rustc-1.99.1-aarch64-unknown-linux-gnu.tar.gz", "e4656174f0ba5ea3dab5f58d069b7afae6d7616187de31c65cb6432e4f941399"),
        archive!("cargo-1.99.1-aarch64-unknown-linux-gnu.tar.gz", "201dbeac1795713b98aeae044e01695e70ae2ea3ded42683ebce5a8a1c90f8a6"),
    ),
    (
        "x86_64-apple-darwin",
        archive!("rustc-1.99.1-x86_64-apple-darwin.tar.gz", "dad7c1300549bc846e1f02652fa11d131b86cdbb8288d64da5f62b4504d62a8f"),
        archive!("cargo-1.99.1-x86_64-apple-darwin.tar.gz", "ed05dab7a703d1b4c6fa5cec8e99272cb1c3902a323986c80e0bc57915c85ddd"),
    ),
    (
        "aarch64-apple-darwin",
        archive!("rustc-1.99.1-aarch64-apple-darwin.tar.gz", "cc998c1dc8df006106472357aa87838b2da3f7b25446b98a94cfd58796cb0610"),
        archive!("cargo-1.99.1-aarch64-apple-darwin.tar.gz", "b5cc7634f919949c3e5e131123f813416dc47f6b809a5371d12f1f593595ae13"),
    ),
];

/// The host crabsim was built for, as Rust names it, if Rust 1.99.1 has a compiler for it.
pub fn host() -> Option<&'static str> {
    let host = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64", "windows") => "aarch64-pc-windows-msvc",
        ("x86_64", "linux") if cfg!(target_env = "gnu") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") if cfg!(target_env = "gnu") => "aarch64-unknown-linux-gnu",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("aarch64", "macos") => "aarch64-apple-darwin",
        _ => return None,
    };
    Some(host)
}

/// The archives for `host`.
pub fn pins_for(host: &str) -> Option<Pins> {
    HOSTS.iter().find(|(name, _, _)| *name == host).map(|&(_, rustc, cargo)| Pins { rustc, cargo, wasm_std: WASM_STD })
}

/// Fetches a file, writing it to `into` and saying how far it is, which may stop it.
pub trait Fetch: Send + Sync {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String>;
}

/// Fetches over HTTPS, naming itself only as crabsim.
pub struct Https {
    agent: ureq::Agent,
}

impl Default for Https {
    fn default() -> Https {
        let config = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(30))).user_agent("crabsim").build();
        Https { agent: config.into() }
    }
}

impl Fetch for Https {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        let response = self.agent.get(url).call().map_err(|error| error.to_string())?;
        let total = response.headers().get("content-length").and_then(|value| value.to_str().ok()).and_then(|value| value.parse().ok());
        copy_with_progress(&mut response.into_body().into_reader(), into, total, progress)
    }
}

/// Copies `from` into `into`, saying how far it is.
pub fn copy_with_progress(from: &mut dyn Read, into: &mut dyn Write, total: Option<u64>, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
    let mut buffer = vec![0; 64 * 1024];
    let mut done = 0u64;
    loop {
        let read = from.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            return Ok(());
        }
        into.write_all(&buffer[..read]).map_err(|error| error.to_string())?;
        done += read as u64;
        if !progress(done, total) {
            return Err("cancelled".to_string());
        }
    }
}

/// An installed Rust: the folder holding `sysroot/` (the compiler, cargo and the standard
/// libraries), `guest/` (crabsim's `crabsim-guest`) and `cargo-home/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolchain {
    root: PathBuf,
}

/// Written last into an install, so a folder without it is no install.
const INSTALLED: &str = "installed";

impl Toolchain {
    /// Where the install for this interface version lives in crabsim's own folder `home`.
    pub fn folder(home: &Path) -> PathBuf {
        home.join("rust").join(format!("v{INTERFACE_VERSION}"))
    }

    /// The install in `home`, if it is complete.
    pub fn installed(home: &Path) -> Option<Toolchain> {
        let root = Toolchain::folder(home);
        root.join(INSTALLED).is_file().then_some(Toolchain { root })
    }

    fn program(&self, name: &str) -> PathBuf {
        self.root.join("sysroot").join("bin").join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    }

    pub fn cargo(&self) -> PathBuf {
        self.program("cargo")
    }

    pub fn rustc(&self) -> PathBuf {
        self.program("rustc")
    }

    pub fn guest(&self) -> PathBuf {
        self.root.join("guest")
    }

    fn cargo_home(&self) -> PathBuf {
        self.root.join("cargo-home")
    }

    /// Refreshes this install's copy of `crabsim-guest` if it differs from the one this crabsim
    /// carries, leaving unchanged files untouched.
    pub fn sync_guest(&self) -> Result<(), String> {
        self.hold_guest().map(|_| ())
    }

    /// Holds a lock on this install's `crabsim-guest` for the duration of a build, refreshing any
    /// missing or stale files first under an exclusive lock.
    fn hold_guest(&self) -> Result<std::fs::File, String> {
        let io = |error: std::io::Error| format!("the guest lock in {} can't be held: {error}", self.root.display());
        std::fs::create_dir_all(&self.root).map_err(io)?;
        let lock = std::fs::File::options().create(true).truncate(false).read(true).write(true).open(self.root.join(GUEST_LOCK)).map_err(io)?;
        lock.lock_shared().map_err(io)?;
        if guest_matches(&self.guest()) {
            return Ok(lock);
        }
        // Release the shared lock before taking the exclusive lock so Windows does not deadlock.
        lock.unlock().map_err(io)?;
        lock.lock().map_err(io)?;
        write_guest(&self.root)?;
        Ok(lock)
    }
}

/// `crabsim-guest` as crabsim builds modules against it: its sources, with a manifest for
/// WebAssembly alone, so a module's lock file names nothing else.
const GUEST_LIB: &str = include_str!("../../guest/src/lib.rs");
const GUEST_SYS: &str = include_str!("../../guest/src/sys.rs");
const GUEST_TABLES: &str = include_str!("../../guest/src/tables.rs");
const GUEST_MANIFEST: &str = "# crabsim-guest as crabsim builds code modules against it, for WebAssembly alone.\n\
     [package]\nname = \"crabsim-guest\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\nbuild = false\n";
const GUEST_FILES: [(&str, &str); 4] = [("Cargo.toml", GUEST_MANIFEST), ("src/lib.rs", GUEST_LIB), ("src/sys.rs", GUEST_SYS), ("src/tables.rs", GUEST_TABLES)];
const GUEST_LOCK: &str = "guest.lock";

fn guest_matches(guest: &Path) -> bool {
    GUEST_FILES.iter().all(|(relative, text)| std::fs::read(guest.join(relative)).ok().as_deref() == Some(text.as_bytes()))
}

fn write_guest(root: &Path) -> Result<(), String> {
    let io = |error: std::io::Error| format!("the install in {} can't be finished: {error}", root.display());
    let guest = root.join("guest");
    std::fs::create_dir_all(guest.join("src")).map_err(io)?;
    for (relative, text) in GUEST_FILES {
        let path = guest.join(relative);
        if std::fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
            continue;
        }
        let name = path.file_name().expect("guest file has a name").to_string_lossy();
        let temporary = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
        if let Err(error) = std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, &path)) {
            let _ = std::fs::remove_file(&temporary);
            return Err(io(error));
        }
    }
    Ok(())
}

/// Writes crabsim's `crabsim-guest` and the mark of a complete install into `root`, whose
/// `sysroot/` is there. An install's last step, and how tests make an install of a Rust they have.
pub fn finish(root: &Path) -> Result<Toolchain, String> {
    let io = |error: std::io::Error| format!("the install in {} can't be finished: {error}", root.display());
    write_guest(root)?;
    std::fs::create_dir_all(root.join("cargo-home")).map_err(io)?;
    std::fs::write(root.join(INSTALLED), format!("{{\"rust\": \"{RUST_VERSION}\", \"interface\": {INTERFACE_VERSION}}}\n")).map_err(io)?;
    Ok(Toolchain { root: root.to_path_buf() })
}

/// How far an install is, in words.
#[derive(Debug, Clone, PartialEq)]
pub enum InstallPhase {
    Running(String),
    Failed(String),
    Done,
}

/// An install running on a thread of this process.
pub struct Install {
    phase: Mutex<InstallPhase>,
    changed: Condvar,
}

impl Install {
    pub fn phase(&self) -> InstallPhase {
        self.phase.lock().expect("install lock").clone()
    }

    fn set(&self, phase: InstallPhase) {
        *self.phase.lock().expect("install lock") = phase;
        self.changed.notify_all();
    }

    /// Waits until it ends or `until`, or `stop` says to; gives the phase then.
    pub fn wait(&self, until: Instant, stop: &dyn Fn() -> bool) -> InstallPhase {
        let mut phase = self.phase.lock().expect("install lock");
        loop {
            if !matches!(*phase, InstallPhase::Running(_)) || stop() {
                return phase.clone();
            }
            let now = Instant::now();
            if now >= until {
                return phase.clone();
            }
            let wait = (until - now).min(Duration::from_millis(200));
            phase = self.changed.wait_timeout(phase, wait).expect("install lock").0;
        }
    }
}

/// The installs running in this process, by crabsim's own folder.
static INSTALLS: Mutex<Vec<(PathBuf, Arc<Install>)>> = Mutex::new(Vec::new());

/// Starts installing into `home` on a thread, or gives the install already running there.
pub fn start_install(home: &Path, pins: Pins, fetch: Arc<dyn Fetch>) -> Arc<Install> {
    let mut installs = INSTALLS.lock().expect("installs lock");
    installs.retain(|(_, install)| matches!(install.phase(), InstallPhase::Running(_)));
    if let Some((_, install)) = installs.iter().find(|(at, _)| at == home) {
        return install.clone();
    }
    let install = Arc::new(Install { phase: Mutex::new(InstallPhase::Running("starting".to_string())), changed: Condvar::new() });
    installs.push((home.to_path_buf(), install.clone()));
    let (running, home) = (install.clone(), home.to_path_buf());
    std::thread::spawn(move || {
        let outcome = install_into(&home, &pins, fetch.as_ref(), &mut |step| {
            running.set(InstallPhase::Running(step));
            true
        });
        running.set(match outcome {
            Ok(_) => InstallPhase::Done,
            Err(error) => InstallPhase::Failed(error),
        });
    });
    install
}

/// Installs Rust into `home`, telling `report` each step and how far a download is, which stops
/// it by answering false. Leaves nothing of a failed install.
pub fn install_into(home: &Path, pins: &Pins, fetch: &dyn Fetch, report: &mut dyn FnMut(String) -> bool) -> Result<Toolchain, String> {
    if let Some(toolchain) = Toolchain::installed(home) {
        toolchain.sync_guest()?;
        return Ok(toolchain);
    }
    let rust = home.join("rust");
    std::fs::create_dir_all(&rust).map_err(|error| format!("{} can't be made: {error}", rust.display()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.subsec_nanos());
    let staging = rust.join(format!("installing-{}-{nanos}", std::process::id()));
    let outcome = stage(&staging, pins, fetch, report).and_then(|()| {
        let target = Toolchain::folder(home);
        if target.exists() && Toolchain::installed(home).is_none() {
            std::fs::remove_dir_all(&target).map_err(|error| format!("an unfinished install in {} can't be removed: {error}", target.display()))?;
        }
        match std::fs::rename(&staging, &target) {
            Ok(()) => Ok(()),
            // Another process finished first.
            Err(_) if Toolchain::installed(home).is_some() => Ok(()),
            Err(error) => Err(format!("the install can't be moved into {}: {error}", target.display())),
        }
    });
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    outcome?;
    Toolchain::installed(home).ok_or_else(|| "the install ended without its mark".to_string())
}

fn stage(staging: &Path, pins: &Pins, fetch: &dyn Fetch, report: &mut dyn FnMut(String) -> bool) -> Result<(), String> {
    let io = |what: &'static str| move |error: std::io::Error| format!("{what}: {error}");
    let downloads = staging.join("downloads");
    let unpacked = staging.join("unpacked");
    let sysroot = staging.join("sysroot");
    for dir in [&downloads, &unpacked, &sysroot] {
        std::fs::create_dir_all(dir).map_err(io("the install's folder can't be made"))?;
    }
    for (index, (what, archive)) in pins.archives().into_iter().enumerate() {
        let file = downloads.join(format!("{index}.tar.gz"));
        fetch_checked(fetch, archive, &file, what, report)?;
        if !report(format!("unpacking {what}")) {
            return Err("cancelled".to_string());
        }
        let into = unpacked.join(index.to_string());
        std::fs::create_dir_all(&into).map_err(io("the install's folder can't be made"))?;
        let reader = std::fs::File::open(&file).map_err(io("a download can't be read"))?;
        tar::Archive::new(flate2::read::GzDecoder::new(reader)).unpack(&into).map_err(|error| format!("{what} can't be unpacked: {error}"))?;
        std::fs::remove_file(&file).map_err(io("a download can't be removed"))?;
        merge_components(&into, &sysroot)?;
        std::fs::remove_dir_all(&into).map_err(io("an unpacked archive can't be removed"))?;
    }
    finish(staging)?;
    let _ = std::fs::remove_dir_all(&downloads);
    let _ = std::fs::remove_dir_all(&unpacked);
    Ok(())
}

/// Copies each component a Rust archive lists in its `components` file into `sysroot`, as its
/// installer would.
fn merge_components(unpacked: &Path, sysroot: &Path) -> Result<(), String> {
    let top = std::fs::read_dir(unpacked).map_err(|error| error.to_string())?.filter_map(Result::ok).find(|entry| entry.path().is_dir()).ok_or("an archive holds no folder")?.path();
    let listed = std::fs::read_to_string(top.join("components")).map_err(|error| format!("an archive lists no components: {error}"))?;
    for component in listed.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if component.contains(['/', '\\']) || component == ".." {
            return Err(format!("an archive lists an odd component `{component}`"));
        }
        copy_tree(&top.join(component), sysroot, true)?;
    }
    Ok(())
}

/// Copies the files under `from` into `into`, leaving out an installer's `manifest.in` at the top.
fn copy_tree(from: &Path, into: &Path, top: bool) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|error| format!("{} can't be made: {error}", into.display()))?;
    for entry in std::fs::read_dir(from).map_err(|error| format!("{} can't be read: {error}", from.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let target = into.join(entry.file_name());
        if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
            copy_tree(&path, &target, false)?;
        } else if !(top && entry.file_name() == "manifest.in") {
            std::fs::copy(&path, &target).map_err(|error| format!("{} can't be copied: {error}", path.display()))?;
        }
    }
    Ok(())
}

/// Downloads `archive` into `file`, checking its SHA-256 as it comes.
fn fetch_checked(fetch: &dyn Fetch, archive: Archive, file: &Path, what: &str, report: &mut dyn FnMut(String) -> bool) -> Result<(), String> {
    struct Hashing<W: Write> {
        hasher: Sha256,
        into: W,
    }
    impl<W: Write> Write for Hashing<W> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let written = self.into.write(bytes)?;
            self.hasher.update(&bytes[..written]);
            Ok(written)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.into.flush()
        }
    }
    let out = std::fs::File::create(file).map_err(|error| format!("{} can't be written: {error}", file.display()))?;
    let mut hashing = Hashing { hasher: Sha256::new(), into: std::io::BufWriter::new(out) };
    let mut last = 0;
    fetch
        .fetch(archive.url, &mut hashing, &mut |done, total| {
            let percent = total.filter(|total| *total > 0).map(|total| done * 100 / total);
            let step = match percent {
                Some(percent) => format!("downloading {what}, {percent}% of {} MB", total.unwrap_or(0) / 1_000_000),
                None => format!("downloading {what}, {} MB", done / 1_000_000),
            };
            // Says so every percent or megabyte, not every chunk.
            let mark = percent.unwrap_or(done / 1_000_000);
            if mark != last {
                last = mark;
                return report(step);
            }
            true
        })
        .map_err(|error| format!("{what} can't be downloaded from {}: {error}", archive.url))?;
    hashing.flush().map_err(|error| error.to_string())?;
    let hash: String = hashing.hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if hash != archive.sha256 {
        return Err(format!("{what} downloaded from {} isn't the file crabsim knows: its SHA-256 is {hash}, not {}", archive.url, archive.sha256));
    }
    Ok(())
}

// --- allowing ---

/// Where the user allowed the install for good, in crabsim's own folder.
fn allowed_for_good(home: &Path) -> PathBuf {
    home.join("rust").join("allowed")
}

/// Where the user allowed it for one models folder, in its `.crabsim`.
fn allowed_here(crabsim_folder: &Path) -> PathBuf {
    crabsim_folder.join("rust-allowed")
}

/// Where an agent's wish for Rust waits for the user, in the models folder's `.crabsim`, which
/// the window shows as a card.
pub fn wanted_file(crabsim_folder: &Path) -> PathBuf {
    crabsim_folder.join("rust-wanted")
}

/// Whether the user allowed the install for this models folder or for good.
pub fn allowed(home: &Path, crabsim_folder: &Path) -> bool {
    allowed_for_good(home).is_file() || allowed_here(crabsim_folder).is_file()
}

/// Keeps the user's allowance, and takes away an agent's wish, now answered.
pub fn allow(home: &Path, crabsim_folder: &Path, for_good: bool) -> Result<(), String> {
    keep_allowance(&if for_good { allowed_for_good(home) } else { allowed_here(crabsim_folder) })?;
    let _ = std::fs::remove_file(wanted_file(crabsim_folder));
    Ok(())
}

/// Keeps the user's allowance for every models folder.
pub fn allow_for_good(home: &Path) -> Result<(), String> {
    keep_allowance(&allowed_for_good(home))
}

fn keep_allowance(file: &Path) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{} can't be made: {error}", parent.display()))?;
    }
    std::fs::write(file, format!("Rust {RUST_VERSION} for crabsim's code modules, allowed by the user\n")).map_err(|error| format!("{} can't be written: {error}", file.display()))
}

/// Notes that `agent` asked for Rust, for the window's card.
pub fn want(crabsim_folder: &Path, agent: &str) {
    let _ = std::fs::create_dir_all(crabsim_folder);
    let _ = std::fs::write(wanted_file(crabsim_folder), format!("{agent}\n"));
}

/// Who asked for Rust and still waits for the user, if anyone.
pub fn wanted_by(crabsim_folder: &Path) -> Option<String> {
    std::fs::read_to_string(wanted_file(crabsim_folder)).ok().map(|text| text.trim().to_string())
}

/// About how many megabytes an install downloads, for the user's consent.
pub fn download_megabytes() -> u64 {
    // From Rust 1.99.1's archives for x86_64 Linux: 141, 15 and 35 MB.
    190
}

// --- building ---

/// One problem a build found, where it is in the module.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct BuildProblem {
    /// `error` or `warning`.
    pub level: String,
    /// The source file, relative to the module's folder, such as `src/lib.rs`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u64>,
    pub message: String,
    /// The compiler's own text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rendered: String,
}

/// A module's `Cargo.toml` for a build, against crabsim's `crabsim-guest` at `guest`: a
/// WebAssembly library with no build script, in a workspace of its own.
pub fn build_manifest(module: &str, guest: &Path) -> String {
    let guest = guest.display().to_string().replace('\\', "/");
    format!(
        "# Written by crabsim, which keeps it: changes to it are written over (spec issue 156).\n\
         [package]\nname = \"{module}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\nbuild = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [dependencies]\ncrabsim-guest = {{ path = \"{guest}\" }}\n\n\
         [profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\n\n\
         [workspace]\n"
    )
}

/// A module's `Cargo.toml` as `write_code` leaves it until the first build.
pub fn starting_manifest(module: &str) -> String {
    format!(
        "# Written by crabsim, which keeps it: changes to it are written over (spec issue 156).\n\
         [package]\nname = \"{module}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\nbuild = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [dependencies]\ncrabsim-guest = \"0.1\"\n"
    )
}

/// A module's `Cargo.lock`: the module and `crabsim-guest`, nothing else.
pub fn lock_file(module: &str) -> String {
    let guest = "[[package]]\nname = \"crabsim-guest\"\nversion = \"0.1.0\"\n";
    let own = format!("[[package]]\nname = \"{module}\"\nversion = \"0.1.0\"\ndependencies = [\n \"crabsim-guest\",\n]\n");
    let (first, second) = if module < "crabsim-guest" { (own.as_str(), guest) } else { (guest, own.as_str()) };
    format!("# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n{first}\n{second}")
}

/// What building one module gave.
pub struct Built {
    /// Its `.wasm`, when it built.
    pub wasm: Option<Vec<u8>>,
    pub problems: Vec<BuildProblem>,
}

/// Builds the module in `crate_folder` with `toolchain`, offline and locked, into its `target/`.
pub fn build(toolchain: &Toolchain, crate_folder: &Path, module: &str) -> Result<Built, String> {
    build_as(toolchain, crate_folder, module, false)
}

/// Builds the module as `build` does, but unoptimised and with debug information, so a debugger
/// can stop at its lines and read its variables (spec issue 156, PR 3c-2). Arithmetic wraps and
/// debug assertions are off, as in the build runs use, so the code behaves the same.
pub fn build_for_debugging(toolchain: &Toolchain, crate_folder: &Path, module: &str) -> Result<Built, String> {
    build_as(toolchain, crate_folder, module, true)
}

fn build_as(toolchain: &Toolchain, crate_folder: &Path, module: &str, debug: bool) -> Result<Built, String> {
    let _guest = toolchain.hold_guest()?;
    std::fs::write(crate_folder.join("Cargo.toml"), build_manifest(module, &toolchain.guest())).map_err(|error| format!("the module's Cargo.toml can't be written: {error}"))?;
    std::fs::write(crate_folder.join("Cargo.lock"), lock_file(module)).map_err(|error| format!("the module's Cargo.lock can't be written: {error}"))?;
    let bin = toolchain.root.join("sysroot").join("bin");
    let mut command = std::process::Command::new(toolchain.cargo());
    command
        .args(["build", if debug { "--profile=dev" } else { "--release" }, "--offline", "--locked", "--target", "wasm32-unknown-unknown", "--message-format=json", "--quiet"])
        .current_dir(crate_folder)
        .env_clear()
        .env("CARGO_PROFILE_DEV_DEBUG", "true")
        .env("CARGO_PROFILE_DEV_OVERFLOW_CHECKS", "false")
        .env("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false")
        .env("PATH", &bin)
        .env("CARGO_HOME", toolchain.cargo_home())
        .env("RUSTC", toolchain.rustc())
        .env("CARGO_TARGET_DIR", crate_folder.join("target"))
        .env("CARGO_TERM_COLOR", "never")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // What a program needs on Windows to start, and a temporary folder.
    for kept in ["SystemRoot", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR", "USERPROFILE", "HOME"] {
        if let Some(value) = std::env::var_os(kept) {
            command.env(kept, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window of its own when crabsim's window builds.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|error| format!("cargo can't be started from {}: {error}", toolchain.cargo().display()))?;
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let out = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let err = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() > BUILD_MOST {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("building `{module}` took longer than {} s, so crabsim stopped it", BUILD_MOST.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let mut problems = problems_in(&stdout, crate_folder);
    let wasm_file = crate_folder.join("target/wasm32-unknown-unknown").join(if debug { "debug" } else { "release" }).join(format!("{module}.wasm"));
    if status.success() {
        let wasm = std::fs::read(&wasm_file).map_err(|error| format!("the build left no {}: {error}", wasm_file.display()))?;
        return Ok(Built { wasm: Some(wasm), problems });
    }
    if !problems.iter().any(|problem| problem.level == "error") {
        // Cargo's own failure, such as a manifest it can't read, comes on stderr.
        let message = stderr.lines().filter(|line| !line.trim().is_empty()).take(20).collect::<Vec<_>>().join("\n");
        problems.push(BuildProblem { level: "error".to_string(), file: None, line: None, column: None, message: if message.is_empty() { "cargo failed".to_string() } else { message }, rendered: String::new() });
    }
    Ok(Built { wasm: None, problems })
}

/// The compiler's errors and warnings among cargo's JSON messages, each at its first own span.
fn problems_in(stdout: &str, crate_folder: &Path) -> Vec<BuildProblem> {
    let mut problems = Vec::new();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if message["reason"] != "compiler-message" {
            continue;
        }
        let diagnostic = &message["message"];
        let level = diagnostic["level"].as_str().unwrap_or("").to_string();
        if !matches!(level.as_str(), "error" | "warning") || problems.len() >= PROBLEMS_MOST {
            continue;
        }
        let text = diagnostic["message"].as_str().unwrap_or("").to_string();
        // The summary lines (`aborting due to …`, `n warnings emitted`) have no span.
        let spans = diagnostic["spans"].as_array().cloned().unwrap_or_default();
        let span = spans.iter().find(|span| span["is_primary"] == true).or(spans.first());
        if span.is_none() && (text.starts_with("aborting due to") || text.contains("warning emitted") || text.contains("warnings emitted")) {
            continue;
        }
        let file = span.and_then(|span| span["file_name"].as_str()).map(|name| {
            let path = Path::new(name);
            path.strip_prefix(crate_folder).unwrap_or(path).display().to_string().replace('\\', "/")
        });
        problems.push(BuildProblem {
            level,
            file,
            line: span.and_then(|span| span["line_start"].as_u64()),
            column: span.and_then(|span| span["column_start"].as_u64()),
            message: text,
            rendered: diagnostic["rendered"].as_str().unwrap_or("").trim_end().to_string(),
        });
    }
    problems
}

/// Whether a module's sources, its crate's folder, are newer than its built module, the file `wasm`
/// in `folder`, or that isn't there.
pub fn stale(sources: &TreeFolder, folder: &TreeFolder, wasm: &str) -> bool {
    let Some(built) = folder.stamp(wasm).and_then(|stamp| stamp.modified) else { return true };
    let src = sources.folder("src");
    crate::contents::files_of(&src).iter().filter_map(|file| src.stamp(file)?.modified).max().is_some_and(|newest| newest > built)
}

/// Refused until the user allows Rust: says how, and notes the wish for the window.
pub(crate) fn not_allowed(crabsim_folder: &Path, agent: &str) -> OperationError {
    want(crabsim_folder, agent);
    OperationError::new(
        ErrorKind::NotAllowed,
        format!(
            "crabsim builds code with Rust {RUST_VERSION}, which isn't installed, and only the user allows installing it (about {} MB): ask the user to allow it in crabsim's window, or with `crabsim allow rust`, then call build_code again",
            download_megabytes()
        ),
    )
}

/// Still installing after the wait.
pub(crate) fn still_installing(step: &str) -> OperationError {
    OperationError::new(ErrorKind::Installing, format!("crabsim is still installing Rust {RUST_VERSION} ({step}): call build_code again"))
}

/// A failed install, said for the caller.
pub(crate) fn install_failed(error: &str) -> OperationError {
    OperationError::run_error(format!("installing Rust {RUST_VERSION} failed: {error}. build_code tries again when called"))
}
