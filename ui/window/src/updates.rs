//! Whether there is a newer crabsim (ADR 0049, spec issue 478, F12), with no egui types. A crabsim
//! put there by its installer asks GitHub, where crabsim is published, at most once a day, says so
//! once, and downloads the installer only when the user clicks. One built from its source never
//! asks. The words are drawn by `window/update_notes.rs`. Every answer comes from a thread of its
//! own, so nothing here waits.

use crabsim_chat::install::{fetch_checked, fetch_text, Fetch, Job, Progress};
use crabsim_chat::Waker;
use serde_json::{json, Value};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// What GitHub says of the newest release that isn't a draft or a trial.
pub const LATEST: &str = "https://api.github.com/repos/MarcHoff94/crabsim/releases/latest";

/// Where an installer is downloaded from, whatever the answer says.
const DOWNLOADS: &str = "https://github.com/MarcHoff94/crabsim/releases/";

/// How long after asking crabsim asks again by itself.
const ASK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);

/// The key of `chat::REMEMBERED_FILE` the setting and the last answer are kept under.
const KEY: &str = "updates";

/// The folder in crabsim's home the installers are downloaded to.
const FOLDER: &str = "updates";

/// A version as a release and the programs carry it: `0.2.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// This crabsim's.
    pub fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("crabsim's own version is three numbers")
    }

    /// `0.2.0` or a release's tag `v0.2.0`. A trial such as `v0.2.0-beta` is none.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.trim().strip_prefix('v').unwrap_or(text.trim()).split('.').map(|part| part.parse().ok());
        let version = Version([parts.next()??, parts.next()??, parts.next()??]);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Version([major, minor, patch]) = self;
        write!(out, "{major}.{minor}.{patch}")
    }
}

/// A release of crabsim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Its page, which says what is new.
    pub page: String,
    /// None for a release without one that can be checked: its page is all there is to offer.
    pub installer: Option<Installer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Release {
    /// What GitHub answers for a release, taking only what lies under `downloads`.
    fn from_github(answer: &Value, downloads: &str) -> Option<Release> {
        let version = Version::parse(answer["tag_name"].as_str()?)?;
        let page = answer["html_url"].as_str().filter(|page| page.starts_with(downloads))?.to_string();
        let named = format!("crabsim-{version}-setup.exe");
        let asset = answer["assets"].as_array().into_iter().flatten().find(|asset| asset["name"] == named.as_str());
        let installer = asset.and_then(|asset| {
            let url = asset["browser_download_url"].as_str().filter(|url| url.starts_with(downloads))?;
            let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
            Some(Installer { url: url.to_string(), bytes: asset["size"].as_u64().unwrap_or_default(), sha256: sha256.to_string() })
        });
        Some(Release { version, page, installer })
    }

    fn from_kept(kept: &Value) -> Option<Release> {
        let installer = &kept["installer"];
        let installer = installer.is_object().then(|| Some(Installer { url: installer["url"].as_str()?.to_string(), bytes: installer["bytes"].as_u64()?, sha256: installer["sha256"].as_str()?.to_string() })).flatten();
        Some(Release { version: Version::parse(kept["version"].as_str()?)?, page: kept["page"].as_str()?.to_string(), installer })
    }

    fn to_kept(&self) -> Value {
        let installer = self.installer.as_ref().map(|installer| json!({ "url": installer.url, "bytes": installer.bytes, "sha256": installer.sha256 }));
        json!({ "version": self.version.to_string(), "page": self.page, "installer": installer })
    }
}

/// What `REMEMBERED_FILE` keeps, the same for every window.
#[derive(Debug, Clone, Default, PartialEq)]
struct Kept {
    /// The user switched the daily look off.
    off: bool,
    /// When crabsim last asked, in seconds since 1970.
    asked: Option<u64>,
    /// The newest release as last answered.
    newest: Option<Release>,
    /// The version whose note the user put away.
    put_away: Option<Version>,
}

impl Kept {
    fn read(remembered: &Path) -> Kept {
        let kept = &crate::chat::read_whole(remembered)[KEY];
        Kept {
            off: kept["off"] == true,
            asked: kept["asked"].as_u64(),
            newest: Release::from_kept(&kept["newest"]),
            put_away: kept["put_away"].as_str().and_then(Version::parse),
        }
    }

    fn write(&self, remembered: &Path) -> Result<(), String> {
        let mut whole = crate::chat::read_whole(remembered);
        whole[KEY] = json!({
            "off": self.off,
            "asked": self.asked,
            "newest": self.newest.as_ref().map(Release::to_kept),
            "put_away": self.put_away.map(|version| version.to_string()),
        });
        crate::chat::write_whole(remembered, &whole)
    }

    /// Whether a day went by since crabsim asked. A clock put back counts as one.
    fn due(&self, now: u64) -> bool {
        !self.off && self.asked.is_none_or(|asked| asked > now || now - asked >= ASK_AGAIN.as_secs())
    }
}

/// Where a crabsim that was installed learns of newer ones.
#[derive(Clone)]
pub struct Source {
    pub fetch: Arc<dyn Fetch>,
    /// The address that says what the newest release is.
    pub latest: String,
    /// What the addresses it gives must begin with.
    downloads: String,
}

impl Source {
    /// crabsim's releases on GitHub.
    pub fn github(fetch: Arc<dyn Fetch>) -> Source {
        Source { fetch, latest: LATEST.to_string(), downloads: DOWNLOADS.to_string() }
    }

    /// Releases of one's own at `latest`, to try an update.
    pub fn trial(fetch: Arc<dyn Fetch>, latest: String) -> Source {
        Source { fetch, latest, downloads: String::new() }
    }
}

/// What the window says of a newer crabsim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// There is one. `bytes` is its installer's size, none if only its page can be offered.
    There { version: Version, bytes: Option<u64> },
    Downloading(String),
    /// Its installer is on this computer.
    Downloaded { version: Version },
    Failed { version: Version, why: String },
}

/// The installer to start once crabsim has ended, and the file to open again after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub installer: PathBuf,
    pub reopen: Option<PathBuf>,
}

/// Looking for a newer crabsim and getting it, one for the program whichever file is open.
#[derive(Default)]
pub struct Updates {
    /// None for a crabsim built from its source, which looks for nothing.
    source: Option<Source>,
    remembered: Option<PathBuf>,
    kept: Kept,
    looking: Option<Job<Option<Release>>>,
    /// What came of the last look, for Settings.
    looked: Option<Result<(), String>>,
    getting: Option<Job<PathBuf>>,
    /// The user cancelled the download that `getting` still ends.
    cancelled: bool,
    /// Why the last download didn't come.
    failed: Option<String>,
    /// The newest release's installer, once it is here.
    got: Option<PathBuf>,
    /// The user asked to install it: it starts if this closing of the window comes to its end.
    wanted: Option<Install>,
    at_the_end: Arc<Mutex<Option<Install>>>,
}

impl Updates {
    /// Has crabsim look at `source` from now on, keeping what it learns in `remembered`.
    pub fn look_at(&mut self, source: Source, remembered: Option<PathBuf>) {
        (self.source, self.remembered) = (Some(source), remembered);
        self.read_kept();
    }

    fn read_kept(&mut self) {
        self.kept = self.remembered.as_deref().map(Kept::read).unwrap_or_default();
        self.find_the_installer();
    }

    /// Whether this crabsim looks for newer ones at all.
    pub fn looks(&self) -> bool {
        self.source.is_some()
    }

    pub fn by_itself(&self) -> bool {
        !self.kept.off
    }

    pub fn set_by_itself(&mut self, on: bool) -> Result<(), String> {
        self.change(|kept| kept.off = !on)
    }

    /// Changes what is kept, as other windows left it meanwhile.
    fn change(&mut self, change: impl FnOnce(&mut Kept)) -> Result<(), String> {
        let Some(remembered) = &self.remembered else {
            change(&mut self.kept);
            return Ok(());
        };
        self.kept = Kept::read(remembered);
        change(&mut self.kept);
        self.kept.write(remembered)
    }

    /// Takes in what the threads answered, and looks for a newer crabsim when a day went by.
    pub fn follow(&mut self, now: SystemTime, waker: &Waker) {
        if self.source.is_none() {
            return;
        }
        if let Some(looked) = self.looking.as_ref().and_then(Job::outcome) {
            self.looking = None;
            self.looked = Some(match looked {
                Ok(newest) => {
                    let kept = self.change(|kept| kept.newest = newest);
                    self.find_the_installer();
                    kept
                }
                Err(why) => Err(why),
            });
        }
        if let Some(got) = self.getting.as_ref().and_then(Job::outcome) {
            self.getting = None;
            match got {
                Ok(installer) => self.got = Some(installer),
                Err(why) => self.failed = (!self.cancelled).then_some(why),
            }
        }
        if self.looking.is_none() && self.kept.due(seconds(now)) {
            // Another window may have asked since.
            self.read_kept();
            if self.kept.due(seconds(now)) {
                self.look(now, waker);
            }
        }
    }

    /// Asks what the newest release is.
    pub fn look(&mut self, now: SystemTime, waker: &Waker) {
        let Some(source) = self.source.clone().filter(|_| self.looking.is_none()) else { return };
        // Counted before the answer, so that no answer isn't asked for again and again.
        if let Err(why) = self.change(|kept| kept.asked = Some(seconds(now))) {
            // What can't be kept would be asked for at every frame.
            (self.kept.off, self.looked) = (true, Some(Err(why)));
            return;
        }
        let downloaded = self.folder().filter(|_| self.newer().is_none());
        self.looking = Some(Job::spawn(waker.clone(), move |_| {
            // The installer this crabsim came with, which may still have been running until now.
            if let Some(downloaded) = downloaded {
                let _ = std::fs::remove_dir_all(downloaded);
            }
            let answer = fetch_text(source.fetch.as_ref(), &source.latest).map_err(|why| format!("GitHub couldn't be asked: {why}"))?;
            let answer: Value = serde_json::from_str(&answer).map_err(|_| "GitHub's answer can't be read".to_string())?;
            Ok(Release::from_github(&answer, &source.downloads))
        }));
    }

    pub fn looking(&self) -> bool {
        self.looking.is_some()
    }

    /// What came of the last look since crabsim started.
    pub fn looked(&self) -> Option<&Result<(), String>> {
        self.looked.as_ref()
    }

    /// The newest release, if it is newer than this crabsim.
    pub fn newer(&self) -> Option<&Release> {
        self.kept.newest.as_ref().filter(|newest| newest.version > Version::own())
    }

    /// What to say of a newer crabsim, wherever the user looks for it.
    pub fn note(&self) -> Option<Note> {
        let Release { version, installer, .. } = self.newer()?;
        Some(if let Some(job) = &self.getting {
            Note::Downloading(job.progress().map_or_else(|| format!("Downloading crabsim {version}"), |progress: Progress| progress.line()))
        } else if let Some(why) = &self.failed {
            Note::Failed { version: *version, why: why.clone() }
        } else if self.got.is_some() {
            Note::Downloaded { version: *version }
        } else {
            Note::There { version: *version, bytes: installer.as_ref().map(|installer| installer.bytes) }
        })
    }

    /// What to say of it by itself: nothing once the user put it away, until something newer comes.
    pub fn note_unasked(&self) -> Option<Note> {
        self.note().filter(|_| self.newer().map(|newest| newest.version) != self.kept.put_away)
    }

    pub fn put_away(&mut self) -> Result<(), String> {
        let version = self.newer().map(|newest| newest.version);
        self.change(|kept| kept.put_away = version)
    }

    fn folder(&self) -> Option<PathBuf> {
        Some(self.remembered.as_deref()?.parent()?.join(FOLDER))
    }

    fn installer_file(&self) -> Option<PathBuf> {
        Some(self.folder()?.join(format!("crabsim-{}-setup.exe", self.newer()?.version)))
    }

    /// Whether the newest release's installer is here already, from before crabsim started.
    fn find_the_installer(&mut self) {
        self.got = self.installer_file().filter(|file| file.is_file());
    }

    /// Downloads the newest release's installer.
    pub fn download(&mut self, waker: &Waker) {
        let (Some(source), Some(file), None) = (self.source.clone(), self.installer_file(), &self.getting) else { return };
        let Some((installer, version)) = self.newer().and_then(|newest| Some((newest.installer.clone()?, newest.version))) else { return };
        (self.failed, self.cancelled) = (None, false);
        // Checked before it gets its name, under which the next start finds it. Another window may
        // download it too.
        let coming = file.with_extension(format!("{}.part", std::process::id()));
        self.getting = Some(Job::spawn(waker.clone(), move |report| {
            remove_broken_off(file.parent());
            fetch_checked(source.fetch.as_ref(), &installer.url, &installer.sha256, &coming, &format!("crabsim {version}"), "GitHub gives", report)?;
            std::fs::rename(&coming, &file).map_err(|error| format!("crabsim couldn't keep the download: {error}"))?;
            Ok(file)
        }));
    }

    pub fn cancel(&mut self) {
        if let Some(job) = &self.getting {
            job.cancel();
            self.cancelled = true;
        }
    }

    /// The user wants the installer that is here to run, which crabsim has to end for. Whether
    /// there is one.
    pub fn install(&mut self, reopen: Option<PathBuf>) -> bool {
        self.wanted = self.got.clone().map(|installer| Install { installer, reopen });
        self.wanted.is_some()
    }

    /// The window stays open, or closes for another reason.
    pub fn dont_install(&mut self) {
        self.wanted = None;
    }

    /// The window closes now.
    pub fn closes(&mut self) {
        *self.at_the_end.lock().unwrap_or_else(PoisonError::into_inner) = self.wanted.take();
    }

    /// What the program is to start as it ends, filled in as the window closes.
    pub fn at_the_end(&self) -> Arc<Mutex<Option<Install>>> {
        self.at_the_end.clone()
    }
}

fn seconds(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Removes what downloads left that broke off with crabsim, not those another window may be at.
fn remove_broken_off(folder: Option<&Path>) {
    const LONG_AGO: Duration = Duration::from_secs(60 * 60);
    for entry in folder.and_then(|folder| std::fs::read_dir(folder).ok()).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|metadata| metadata.modified()).is_ok_and(|then| then.elapsed().is_ok_and(|ago| ago > LONG_AGO));
        if old && entry.path().extension().is_some_and(|ending| ending == "part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::io::Write;

    /// Answers what a test put at each address, and counts what was asked for.
    #[derive(Default)]
    struct Web {
        serves: Mutex<HashMap<String, Vec<u8>>>,
        asked: Mutex<Vec<String>>,
    }

    impl Fetch for Web {
        fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
            self.asked.lock().unwrap().push(url.to_string());
            let serves = self.serves.lock().unwrap();
            let served = serves.get(url).ok_or("no such page")?;
            into.write_all(served).map_err(|error| error.to_string())?;
            if progress(served.len() as u64, None) { Ok(()) } else { Err("cancelled".to_string()) }
        }
    }

    const INSTALLER: &[u8] = b"an installer";

    fn release(version: &str, digest: &str) -> Value {
        let url = format!("{DOWNLOADS}download/v{version}/crabsim-{version}-setup.exe");
        json!({
            "tag_name": format!("v{version}"),
            "html_url": format!("{DOWNLOADS}tag/v{version}"),
            "assets": [{ "name": format!("crabsim-{version}-setup.exe"), "browser_download_url": url, "size": 12, "digest": digest }],
        })
    }

    fn digest() -> String {
        format!("sha256:{}", Sha256::digest(INSTALLER).iter().map(|byte| format!("{byte:02x}")).collect::<String>())
    }

    struct Trial {
        web: Arc<Web>,
        updates: Updates,
        waker: Waker,
        kept: PathBuf,
        now: SystemTime,
    }

    impl Trial {
        fn new(name: &str, answer: &Value) -> Trial {
            let home = std::env::temp_dir().join(format!("crabsim-updates-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(&home).unwrap();
            let web = Arc::new(Web::default());
            web.serves.lock().unwrap().insert(LATEST.to_string(), answer.to_string().into_bytes());
            web.serves.lock().unwrap().insert(format!("{DOWNLOADS}download/v9.1.0/crabsim-9.1.0-setup.exe"), INSTALLER.to_vec());
            let mut trial = Trial { web, updates: Updates::default(), waker: Arc::new(|| {}), kept: home.join("window.json"), now: SystemTime::now() };
            trial.start();
            trial
        }

        /// crabsim starts once more.
        fn start(&mut self) {
            self.updates = Updates::default();
            self.updates.look_at(Source::github(self.web.clone()), Some(self.kept.clone()));
        }

        /// Frames until nothing goes on any more.
        fn frames(&mut self) {
            let began = std::time::Instant::now();
            loop {
                self.updates.follow(self.now, &self.waker);
                if !self.updates.looking() && self.updates.getting.is_none() {
                    return;
                }
                assert!(began.elapsed() < Duration::from_secs(20), "it ends");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn asked(&self) -> usize {
            self.web.asked.lock().unwrap().len()
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.kept.parent().unwrap());
        }
    }

    #[test]
    fn versions_are_compared_by_number() {
        let version = |text| Version::parse(text);
        assert!(version("v0.10.0") > version("0.9.12"));
        assert_eq!(version("v1.2.3").unwrap().to_string(), "1.2.3");
        for none in ["v1.2", "1.2.3.4", "v0.2.0-beta", "", "newest"] {
            assert_eq!(version(none), None, "{none}");
        }
        assert_eq!(Version::own().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn it_asks_once_a_day_and_not_when_switched_off() {
        let mut trial = Trial::new("daily", &release("9.1.0", &digest()));
        trial.frames();
        assert_eq!(trial.asked(), 1);
        assert_eq!(trial.updates.note_unasked(), Some(Note::There { version: Version([9, 1, 0]), bytes: Some(12) }));
        trial.start();
        trial.frames();
        assert_eq!(trial.asked(), 1, "another start the same day asks nothing");
        assert!(trial.updates.note_unasked().is_some(), "and still knows of it");
        trial.now += ASK_AGAIN;
        trial.frames();
        assert_eq!(trial.asked(), 2);
        trial.updates.set_by_itself(false).unwrap();
        trial.start();
        trial.now += 3 * ASK_AGAIN;
        trial.frames();
        assert_eq!(trial.asked(), 2, "switched off, it never asks");
        trial.updates.look(trial.now, &trial.waker.clone());
        trial.frames();
        assert_eq!(trial.asked(), 3, "but when the user does");
    }

    #[test]
    fn a_crabsim_built_from_its_source_asks_nothing() {
        let mut updates = Updates::default();
        let waker: Waker = Arc::new(|| {});
        updates.follow(SystemTime::now(), &waker);
        updates.look(SystemTime::now(), &waker);
        assert!(!updates.looks() && !updates.looking() && updates.note().is_none());
    }

    #[test]
    fn an_older_or_strange_answer_says_nothing() {
        for (name, answer) in [("same", release(env!("CARGO_PKG_VERSION"), &digest())), ("none", json!({ "message": "Not Found" })), ("beta", release("9.1.0-beta", &digest()))] {
            let mut trial = Trial::new(name, &answer);
            trial.frames();
            assert_eq!((trial.asked(), trial.updates.note()), (1, None), "{name}");
            assert_eq!(trial.updates.looked(), Some(&Ok(())));
        }
        let mut elsewhere = release("9.1.0", &digest());
        elsewhere["assets"][0]["browser_download_url"] = json!("https://example.org/crabsim-9.1.0-setup.exe");
        let mut trial = Trial::new("elsewhere", &elsewhere);
        trial.frames();
        assert_eq!(trial.updates.note(), Some(Note::There { version: Version([9, 1, 0]), bytes: None }), "only its page is offered");
    }

    #[test]
    fn no_answer_is_said_only_in_settings_and_not_asked_for_again() {
        let mut trial = Trial::new("offline", &json!({}));
        trial.web.serves.lock().unwrap().clear();
        trial.frames();
        trial.frames();
        assert_eq!((trial.asked(), trial.updates.note()), (1, None));
        assert!(trial.updates.looked().unwrap().as_ref().unwrap_err().contains("no such page"));
    }

    #[test]
    fn a_note_put_away_stays_away_until_something_newer_comes() {
        let mut trial = Trial::new("put-away", &release("9.1.0", &digest()));
        trial.frames();
        trial.updates.put_away().unwrap();
        trial.start();
        trial.frames();
        assert!(trial.updates.note_unasked().is_none() && trial.updates.note().is_some(), "Settings still has it");
        trial.web.serves.lock().unwrap().insert(LATEST.to_string(), release("9.2.0", &digest()).to_string().into_bytes());
        trial.now += ASK_AGAIN;
        trial.frames();
        assert!(trial.updates.note_unasked().is_some());
    }

    #[test]
    fn a_download_is_checked_kept_and_started_only_as_the_window_closes() {
        let mut trial = Trial::new("download", &release("9.1.0", &digest()));
        trial.frames();
        trial.updates.download(&trial.waker.clone());
        trial.frames();
        assert_eq!(trial.updates.note(), Some(Note::Downloaded { version: Version([9, 1, 0]) }));
        trial.start();
        trial.frames();
        assert_eq!(trial.updates.note(), Some(Note::Downloaded { version: Version([9, 1, 0]) }), "the next start finds it");
        let end = trial.updates.at_the_end();
        assert!(trial.updates.install(Some("Line.crabsim".into())));
        assert_eq!(*end.lock().unwrap(), None, "the window may still stay open");
        trial.updates.dont_install();
        trial.updates.closes();
        assert_eq!(*end.lock().unwrap(), None);
        trial.updates.install(Some("Line.crabsim".into()));
        trial.updates.closes();
        let install = end.lock().unwrap().take().unwrap();
        assert_eq!((std::fs::read(&install.installer).unwrap(), install.reopen), (INSTALLER.to_vec(), Some("Line.crabsim".into())));
        // Installed, that version is no newer one: its installer goes at the next look.
        let mut kept = crate::chat::read_whole(&trial.kept);
        kept[KEY]["newest"]["version"] = json!(env!("CARGO_PKG_VERSION"));
        crate::chat::write_whole(&trial.kept, &kept).unwrap();
        trial.web.serves.lock().unwrap().insert(LATEST.to_string(), release(env!("CARGO_PKG_VERSION"), &digest()).to_string().into_bytes());
        trial.start();
        trial.now += ASK_AGAIN;
        trial.frames();
        assert!(!install.installer.exists());
    }

    #[test]
    fn a_download_that_isnt_what_github_says_is_thrown_away() {
        let mut trial = Trial::new("wrong", &release("9.1.0", &format!("sha256:{}", "0".repeat(64))));
        trial.frames();
        trial.updates.download(&trial.waker.clone());
        trial.frames();
        let Some(Note::Failed { why, .. }) = trial.updates.note() else { panic!("it is refused") };
        assert!(why.contains("doesn't match the checksum GitHub gives"), "{why}");
        assert_eq!(std::fs::read_dir(trial.kept.parent().unwrap().join(FOLDER)).unwrap().count(), 0);
        assert!(!trial.updates.install(None));
    }
}
