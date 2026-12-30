//! The crabsim file a window works on (ADR 0049, spec issue 478, F8), beyond its models: opening
//! one, the files opened last, what its parts take, and the words for all of it. Everything that
//! reads a whole file is a function to call away from the drawing thread, where the window asks for
//! it (`window/file_windows.rs`). Plain Rust with no egui types.

use crate::workspace::Workspace;
use crabsim_catalogue::{ErrorKind, SafetyCopy, Settings, Source, Unsaved, FILE_EXTENSION};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

// ---------- Choosing a file ----------

/// What the system's own dialog is to ask for.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub kind: PickKind,
    pub title: String,
    /// The folder it begins in.
    pub folder: Option<PathBuf>,
    /// The name proposed for a file to be made.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    /// A crabsim file that is there.
    Open,
    /// A place for a crabsim file to be made.
    Save,
    Folder,
}

/// `path` as a crabsim file is called, with its ending.
pub fn with_ending(path: &Path) -> PathBuf {
    if crabsim_catalogue::is_crabsim_file(path) {
        return path.to_path_buf();
    }
    let mut named = path.as_os_str().to_owned();
    named.push(".");
    named.push(FILE_EXTENSION);
    PathBuf::from(named)
}

/// The path a person typed or pasted: Windows' "Copy as path" puts quotes around it.
pub fn typed_path(typed: &str) -> Option<PathBuf> {
    let typed = typed.trim().trim_matches('"').trim();
    (!typed.is_empty()).then(|| PathBuf::from(typed))
}

/// What a file is called to its user: `Seat line` for `Seat line.crabsim`.
pub fn name_of(file: &Path) -> String {
    let name = if crabsim_catalogue::is_crabsim_file(file) { file.file_stem() } else { file.file_name() };
    name.unwrap_or(file.as_os_str()).to_string_lossy().into_owned()
}

/// `path` for a person to read, without Windows' `\\?\`.
pub fn plain(path: &Path) -> String {
    crate::code_window::plain_path(&path.display().to_string())
}

/// The operating system's title of the window, `file` being the project's.
pub fn title(file: Option<&Path>, unsaved: bool, looking: bool) -> String {
    let Some(file) = file else { return "crabsim".to_string() };
    let (mark, looking) = (if unsaved { "*" } else { "" }, if looking { " (only looking)" } else { "" });
    format!("{mark}{}{looking} - crabsim", name_of(file))
}

// ---------- The files opened last ----------

/// The key of `chat::REMEMBERED_FILE` they are kept under.
const RECENT: &str = "recent_files";

/// How many are kept.
const RECENT_MOST: usize = 10;

/// A file opened before, and the model that was open in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub file: PathBuf,
    pub model: Option<String>,
}

/// The files opened last, the newest first.
pub fn recent(remembered: &Path) -> Vec<Recent> {
    let kept = &crate::chat::read_whole(remembered)[RECENT];
    let one = |entry: &Value| Some(Recent { file: entry["file"].as_str()?.into(), model: entry["model"].as_str().map(str::to_string) });
    kept.as_array().into_iter().flatten().filter_map(one).take(RECENT_MOST).collect()
}

fn keep_recent(remembered: &Path, recent: &[Recent]) -> Result<(), String> {
    let mut whole = crate::chat::read_whole(remembered);
    whole[RECENT] = recent.iter().map(|entry| json!({ "file": entry.file.to_string_lossy(), "model": entry.model })).collect();
    crate::chat::write_whole(remembered, &whole)
}

/// `file` was opened, or `model` in it: it is the newest from now on. Without a model the one open
/// in it last stays known.
pub fn opened(remembered: &Path, file: &Path, model: Option<&str>) -> Result<Vec<Recent>, String> {
    // Read again: another window may have opened one since.
    let mut kept = recent(remembered);
    let before = kept.iter().position(|entry| entry.file == file).map(|at| kept.remove(at));
    let model = model.map(str::to_string).or(before.and_then(|entry| entry.model));
    kept.insert(0, Recent { file: file.to_path_buf(), model });
    kept.truncate(RECENT_MOST);
    keep_recent(remembered, &kept).map(|()| kept)
}

/// Takes `file` off the list.
pub fn forget(remembered: &Path, file: &Path) -> Result<Vec<Recent>, String> {
    let mut kept = recent(remembered);
    kept.retain(|entry| entry.file != file);
    keep_recent(remembered, &kept).map(|()| kept)
}

// ---------- Opening ----------

/// What came of opening a crabsim file.
pub enum Opened {
    Here(Box<Project>),
    /// Another window of this user has it open, and was asked to come to the front.
    InAnotherWindow,
    Refused(CantOpen),
}

/// A crabsim file that was opened.
pub struct Project {
    pub workspace: Workspace,
    pub saving: Saving,
    pub unseen: Unseen,
}

/// Why a crabsim file can't be opened, and what can be done.
#[derive(Debug, Clone, PartialEq)]
pub struct CantOpen {
    pub file: PathBuf,
    pub why: String,
    /// Where a crabsim that can is got.
    pub newer: Option<String>,
    /// The copies crabsim kept of it, newest first.
    pub copies: Vec<SafetyCopy>,
}

/// The name of the file in a project's work folder by which another program asks its window to come
/// to the front.
const COME_FORWARD: &str = "come-forward";

/// Asks the window that has the crabsim file `file` open, if one has, to come to the front. Whether
/// one has.
pub fn bring_forward(file: &Path, home: &Path) -> bool {
    let Some(work) = crabsim_catalogue::window_on(file, home) else { return false };
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    // A window that doesn't come forward is still the one to work in.
    let _ = std::fs::write(work.join(COME_FORWARD), now.as_nanos().to_string());
    true
}

/// Where the window on `workspace` is asked to come to the front.
pub fn asked_forward_at(workspace: &Workspace) -> Option<PathBuf> {
    workspace.crabsim_file()?;
    Some(workspace.catalogue()?.folder().crabsim_folder().join(COME_FORWARD))
}

/// Opens the crabsim file `file`, for crabsim's `home`, and in it `model`, or its only one. It lists
/// and checks the models, which takes seconds where they are large.
pub fn open(file: &Path, model: Option<&str>, home: &Path) -> Opened {
    if bring_forward(file, home) {
        return Opened::InAnotherWindow;
    }
    let refused = |why: String, newer, copies| Opened::Refused(CantOpen { file: file.to_path_buf(), why, newer, copies });
    if !crabsim_catalogue::is_crabsim_file(file) || file.is_dir() {
        return refused(format!("It isn't a crabsim file, whose name ends in .{FILE_EXTENSION}."), None, Vec::new());
    }
    let mut settings = Settings::new(file, Source::Ui);
    settings.home = Some(home.to_path_buf());
    let error = match Workspace::try_open(settings) {
        Ok(mut workspace) => {
            let models = workspace.models();
            let model = match (model, models) {
                (Some(model), _) if models.iter().any(|entry| entry.path == model) => Some(model.to_string()),
                (_, [only]) => Some(only.path.clone()),
                _ => None,
            };
            if let Some(model) = model {
                workspace.open_model(&model);
            }
            let read = workspace.catalogue().map(|catalogue| (Saving::read(catalogue).unwrap_or_default(), Unseen::read(catalogue).unwrap_or_default()));
            let (saving, unseen) = read.unwrap_or_default();
            return Opened::Here(Box::new(Project { workspace, saving, unseen }));
        }
        Err(error) => error,
    };
    let copies = || crabsim_catalogue::safety_copies(file, home);
    match error.kind {
        ErrorKind::FolderInUse => {
            bring_forward(file, home);
            Opened::InAnotherWindow
        }
        ErrorKind::TooNew => {
            let (why, newer) = match error.message.split_once(": get it from ") {
                Some((why, newer)) => (format!("{why}."), Some(newer.to_string())),
                None => (error.message, None),
            };
            refused(why, newer, Vec::new())
        }
        ErrorKind::NotFound if !file.exists() => refused("There is no such file any more.".to_string(), None, copies()),
        ErrorKind::Damaged => {
            // The copies are listed under it, each to be opened.
            let why = error.message.split(". crabsim kept a copy").next().unwrap_or_default();
            refused(format!("{why}."), None, copies())
        }
        _ => refused(crate::status::capitalised(&error.message), None, Vec::new()),
    }
}

/// Makes a new crabsim file at `file`, empty or with the demo model in it.
pub fn make(file: &Path, demo: bool, home: &Path) -> Result<(), String> {
    let made = crabsim_catalogue::make_file(file).map_err(|error| match error.kind {
        ErrorKind::AlreadyExists => already_there(file),
        _ => crate::status::capitalised(&error.message),
    });
    made?;
    if !demo {
        return Ok(());
    }
    let mut settings = Settings::new(file, Source::Cli);
    settings.home = Some(home.to_path_buf());
    let saved = crabsim_catalogue::Catalogue::open(settings).and_then(|catalogue| catalogue.call("write_model", json!({ "path": "demo.json", "text": crate::workspace::DEMO })));
    saved.map(|_| ()).map_err(|error| format!("The demo model can't be saved in it: {error}"))
}

/// What to say where a file is to be made and one lies.
pub fn already_there(file: &Path) -> String {
    format!("There is a file {} already, which crabsim never writes over. Choose another name.", file.file_name().unwrap_or_default().to_string_lossy())
}

/// Copies the crabsim file `copy`, which nobody works in, such as a safety copy, to `to`, where it
/// can be worked on.
pub fn copy_file(copy: &Path, to: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => already_there(to),
        _ => format!("{} can't be written: {error}", plain(to)),
    };
    let mut from = std::fs::File::open(copy).map_err(|error| format!("The copy can't be read: {error}"))?;
    let mut into = std::fs::File::create_new(to).map_err(failed)?;
    std::io::copy(&mut from, &mut into).map(|_| ()).map_err(|error| {
        let _ = std::fs::remove_file(to);
        failed(error)
    })
}

/// How long ago `then` was, in words.
pub fn ago(then: SystemTime, now: SystemTime) -> String {
    let minutes = now.duration_since(then).unwrap_or_default().as_secs() / 60;
    let of = |count: u64, what: &str| format!("{count} {what}{} ago", if count == 1 { "" } else { "s" });
    match minutes {
        0 => "just now".to_string(),
        1..=59 => of(minutes, "minute"),
        60..=1439 => of(minutes / 60, "hour"),
        _ => of(minutes / 1440, "day"),
    }
}

/// Copies the CSV files `files`, by their paths in `from`, beside a crabsim file in `to`, and
/// leaves those that are there already. How many it copied, or why it stopped.
pub fn copy_beside(from: &Path, files: &[String], to: &Path) -> Result<usize, String> {
    let mut copied = 0;
    for file in files {
        let (from, to) = (from.join(file), to.join(file));
        let failed = |error: std::io::Error| format!("{file} can't be copied: {error}");
        if to.exists() {
            continue;
        }
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        std::fs::copy(from, to).map_err(failed)?;
        copied += 1;
    }
    Ok(copied)
}

// ---------- Saving ----------

/// Whether crabsim saves by itself, and what waits to be saved.
#[derive(Debug, Clone, PartialEq)]
pub struct Saving {
    pub automatic: bool,
    pub unsaved: Option<Unsaved>,
}

impl Default for Saving {
    fn default() -> Saving {
        Saving { automatic: true, unsaved: None }
    }
}

impl Saving {
    pub fn read(catalogue: &crabsim_catalogue::Catalogue) -> Result<Saving, String> {
        let read = catalogue.call("get_saving", json!({})).map_err(|error| error.message)?;
        Ok(Saving { automatic: read["automatic"] == true, unsaved: serde_json::from_value(read["unsaved"].clone()).unwrap_or_default() })
    }
}

// ---------- What takes the room ----------

/// `bytes` as a person reads them: `3.4 MB`.
pub fn bytes_words(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} bytes"),
        1_000..=999_999 => format!("{} KB", bytes.div_ceil(1_000)),
        1_000_000..=99_999_999 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{} MB", (bytes as f64 / 1e6).round()),
    }
}

/// A run in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSize {
    pub run: String,
    /// What it was of: its label, scenario or variant, and its model.
    pub about: String,
    pub bytes: u64,
    pub latest_check: bool,
    pub old: bool,
    pub going: bool,
}

/// `get_size`, as the window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Size {
    pub bytes: u64,
    /// Each part that takes room, with what it is.
    pub parts: Vec<(&'static str, &'static str, u64)>,
    pub history: u64,
    pub free: u64,
    pub runs: Vec<RunSize>,
    pub readable_code: Vec<String>,
}

/// The parts by their names in `get_size`, as the window calls them, with what is in each.
const PARTS: [(&str, &str, &str); 6] = [
    ("models", "Models", "The models with their code, libraries and layouts"),
    ("drawings", "Drawings", "The CAD drawings of the layouts"),
    ("results", "Results", "The runs, with what their code read"),
    ("history", "Undo history", "Every change that can still be undone"),
    ("csv", "CSV files", "What the models' code last read of the CSV files beside this file"),
    ("free", "Free", "Room nothing uses any more"),
];

impl Size {
    pub fn read(catalogue: &crabsim_catalogue::Catalogue) -> Result<Size, String> {
        catalogue.call("get_size", json!({})).map(|read| Size::from_json(&read)).map_err(|error| crate::status::capitalised(&error.message))
    }

    pub fn from_json(read: &Value) -> Size {
        let bytes = |part: &str| read["parts"][part].as_u64().unwrap_or_default();
        let run = |run: &Value| {
            let text = |key: &str| run[key].as_str().filter(|text| !text.is_empty()).map(str::to_string);
            let variant = text("experiment").map(|experiment| text("variant").map_or(experiment.clone(), |variant| format!("{experiment}: {variant}")));
            let about: Vec<String> = [text("label"), text("scenario"), variant, text("model")].into_iter().flatten().collect();
            RunSize {
                run: text("run").unwrap_or_default(),
                about: about.join(", "),
                bytes: run["bytes"].as_u64().unwrap_or_default(),
                latest_check: run["latest_check"] == true,
                old: run["old"] == true,
                going: matches!(run["state"].as_str(), Some("queued" | "running")),
            }
        };
        Size {
            bytes: read["bytes"].as_u64().unwrap_or_default(),
            parts: PARTS.iter().map(|(key, name, what)| (*name, *what, bytes(key))).filter(|(.., bytes)| *bytes > 0).collect(),
            history: bytes("history"),
            free: bytes("free"),
            runs: read["runs"].as_array().into_iter().flatten().map(run).collect(),
            readable_code: read["readable_code"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        }
    }

    /// The runs a copy to share may take along.
    pub fn ended(&self) -> impl Iterator<Item = &RunSize> {
        self.runs.iter().filter(|run| !run.going)
    }

    /// About how large a copy with the results of the runs `ticked` is.
    pub fn shared(&self, ticked: &[bool]) -> u64 {
        let left: u64 = self.ended().zip(ticked).filter(|(_, ticked)| !**ticked).map(|(run, _)| run.bytes).sum();
        let going: u64 = self.runs.iter().filter(|run| run.going).map(|run| run.bytes).sum();
        self.bytes.saturating_sub(self.history + self.free + left + going)
    }

    /// The runs "Make smaller" offers to delete.
    pub fn old(&self) -> impl Iterator<Item = &RunSize> {
        self.runs.iter().filter(|run| run.old)
    }
}

// ---------- What a file from someone else brings ----------

/// A text for agents that waits for the user's yes.
#[derive(Debug, Clone, PartialEq)]
pub struct UnseenText {
    /// Such as "Skill: check the line".
    pub title: String,
    pub description: Option<String>,
    /// Each file's path and what it says, or that it can't be shown.
    pub files: Vec<(String, String)>,
    /// The commands it starts on this computer.
    pub starts: Vec<String>,
    pub hash: String,
}

/// `list_unseen`, as the window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Unseen {
    pub texts: Vec<UnseenText>,
    pub code: Option<UnseenCode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnseenCode {
    pub files: Vec<String>,
    pub folder: String,
    pub hash: String,
}

impl Unseen {
    pub fn read(catalogue: &crabsim_catalogue::Catalogue) -> Result<Unseen, String> {
        catalogue.call("list_unseen", json!({})).map(|read| Unseen::from_json(&read)).map_err(|error| error.message)
    }

    /// Says yes to the texts and the code of these hashes. What still waits, or that something
    /// else waits by now.
    pub fn allow(catalogue: &crabsim_catalogue::Catalogue, texts: &[String], code: Option<&str>) -> Result<Unseen, String> {
        let mut input = json!({ "texts": texts });
        if let Some(code) = code {
            input["code"] = json!(code);
        }
        match catalogue.call("allow_unseen", input) {
            Ok(_) => Unseen::read(catalogue),
            Err(error) if error.kind == ErrorKind::Conflict => Err("Something in the file changed since you looked, so nothing was allowed. Look at it again.".to_string()),
            Err(error) => Err(crate::status::capitalised(&error.message)),
        }
    }

    pub fn from_json(read: &Value) -> Unseen {
        let words = |list: &Value| list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
        let string = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let text = |text: &Value| {
            let kind = match text["kind"].as_str() {
                Some("guidance") => "Guidance",
                Some("skill") => "Skill",
                Some("profile") => "Agent profile",
                _ => "File",
            };
            let file = |file: &Value| {
                let said = file["text"].as_str().map_or_else(|| format!("({} that can't be shown as text)", bytes_words(file["size"].as_u64().unwrap_or_default())), str::to_string);
                (string(&file["file"]), said)
            };
            UnseenText {
                title: format!("{kind}: {}", string(&text["name"])),
                description: text["description"].as_str().map(str::to_string),
                files: text["files"].as_array().into_iter().flatten().map(file).collect(),
                starts: words(&text["starts"]),
                hash: string(&text["hash"]),
            }
        };
        let code = &read["code"];
        Unseen {
            texts: read["texts"].as_array().into_iter().flatten().map(text).collect(),
            code: code.is_object().then(|| UnseenCode { files: words(&code["files"]), folder: string(&code["folder"]), hash: string(&code["hash"]) }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty() && self.code.is_none()
    }

    /// What waits, in words: "2 texts for agents and code that uses CSV files".
    pub fn words(&self) -> String {
        let texts = match self.texts.len() {
            0 => None,
            1 => Some("a text for agents".to_string()),
            count => Some(format!("{count} texts for agents")),
        };
        let code = self.code.as_ref().map(|_| "code that uses CSV files".to_string());
        [texts, code].into_iter().flatten().collect::<Vec<_>>().join(" and ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("crabsim-project-file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::canonicalize(folder).unwrap()
    }

    #[test]
    fn names_titles_and_endings() {
        let file = Path::new("/projects/Seat line.crabsim");
        assert_eq!(title(None, false, false), "crabsim");
        assert_eq!(title(Some(file), false, false), "Seat line - crabsim");
        assert_eq!(title(Some(file), true, false), "*Seat line - crabsim");
        assert_eq!(title(Some(file), false, true), "Seat line (only looking) - crabsim");
        assert_eq!(with_ending(Path::new("/a/Line 2.5")), Path::new("/a/Line 2.5.crabsim"));
        assert_eq!(with_ending(Path::new("/a/Line.CRABSIM")), Path::new("/a/Line.CRABSIM"));
        assert_eq!(typed_path(" \"C:\\Lines\\Seat.crabsim\" "), Some(PathBuf::from("C:\\Lines\\Seat.crabsim")));
        assert_eq!(typed_path(" \" \" "), None);
    }

    #[test]
    fn the_file_opened_last_comes_first_and_the_list_stays_short() {
        let folder = folder("recent");
        let kept = folder.join("window.json");
        std::fs::write(&kept, r#"{"theme": "light"}"#).unwrap();
        assert_eq!(recent(&kept), []);
        for number in 0..12 {
            opened(&kept, &folder.join(format!("{number}.crabsim")), None).unwrap();
        }
        let eleven = folder.join("11.crabsim");
        opened(&kept, &eleven, Some("line.json")).unwrap();
        opened(&kept, &folder.join("5.crabsim"), None).unwrap();
        let now = opened(&kept, &eleven, None).unwrap();
        assert_eq!(now, recent(&kept));
        assert_eq!((now.len(), &now[0].file, now[0].model.as_deref()), (10, &eleven, Some("line.json")), "the model open in it stays known");
        assert_eq!(now[1].file, folder.join("5.crabsim"));
        assert!(!forget(&kept, &eleven).unwrap().iter().any(|entry| entry.file == eleven));
        assert_eq!(crate::chat::read_whole(&kept)["theme"], "light", "what else is kept there stays");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_open_in_a_window_brings_that_window_forward() {
        let folder = folder("forward");
        let (file, home) = (folder.join("Line.crabsim"), folder.join("home"));
        make(&file, true, &home).unwrap();
        assert!(make(&file, false, &home).unwrap_err().contains("There is a file Line.crabsim already"));
        assert!(!bring_forward(&file, &home), "no window has it");
        let Opened::Here(project) = open(&file, None, &home) else { panic!("it opens") };
        let workspace = project.workspace;
        assert_eq!(workspace.opened(), Some("demo.json"), "its only model is open");
        assert_eq!(workspace.models().iter().map(|model| model.path.as_str()).collect::<Vec<_>>(), ["demo.json"]);
        let asked = asked_forward_at(&workspace).unwrap();
        assert!(!asked.exists());
        assert!(matches!(open(&file, None, &home), Opened::InAnotherWindow));
        assert!(asked.exists());
        drop(workspace);
        assert!(!bring_forward(&file, &home));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_cant_be_opened_says_why_and_what_can_be_done() {
        let folder = folder("refused");
        let (file, home) = (folder.join("Line.crabsim"), folder.join("home"));
        let refused = |file: &Path| match open(file, None, &home) {
            Opened::Refused(why) => why,
            _ => panic!("it can't be opened"),
        };
        assert!(refused(&file).why.contains("no such file"));
        assert!(refused(&folder).why.contains("isn't a crabsim file"));
        make(&file, true, &home).unwrap();
        // The first opening keeps a copy, which closing waits for.
        drop(open(&file, None, &home));
        std::fs::write(&file, "cut short").unwrap();
        let why = refused(&file);
        assert!(why.why.contains("can't be read") && !why.why.contains("kept a copy"), "{}", why.why);
        assert_eq!(why.copies.len(), 1);
        let rescued = folder.join("Line rescued.crabsim");
        copy_file(&why.copies[0].path, &rescued).unwrap();
        assert!(copy_file(&why.copies[0].path, &rescued).unwrap_err().contains("already"));
        let Opened::Here(project) = open(&rescued, None, &home) else { panic!("the copy opens") };
        assert_eq!(project.workspace.models().len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn times_and_sizes_read_as_words() {
        let now = SystemTime::now();
        let before = |secs| ago(now - Duration::from_secs(secs), now);
        assert_eq!([before(5), before(60), before(7300), before(3 * 86_400)], ["just now", "1 minute ago", "2 hours ago", "3 days ago"]);
        assert_eq!([bytes_words(12), bytes_words(45_100), bytes_words(3_420_000), bytes_words(339_600_000)], ["12 bytes", "46 KB", "3.4 MB", "340 MB"]);
    }

    #[test]
    fn a_shared_copy_leaves_out_what_isnt_ticked_and_the_history() {
        let run = |run: &str, bytes: u64, state: &str| json!({ "run": run, "model": "line.json", "scenario": "Night shift", "started": "", "state": state, "bytes": bytes, "latest_check": true, "old": run == "run-1" });
        let size = Size::from_json(&json!({
            "bytes": 1_000,
            "parts": { "models": 100, "drawings": 0, "csv": 0, "results": 600, "history": 200, "free": 100 },
            "runs": [run("run-3", 100, "running"), run("run-2", 300, "done"), run("run-1", 200, "done")],
            "readable_code": ["code/routing"],
        }));
        assert_eq!(size.parts.iter().map(|part| part.0).collect::<Vec<_>>(), ["Models", "Results", "Undo history", "Free"]);
        assert_eq!(size.ended().map(|run| run.run.as_str()).collect::<Vec<_>>(), ["run-2", "run-1"]);
        assert_eq!((size.shared(&[true, true]), size.shared(&[true, false])), (600, 400));
        assert_eq!(size.runs[1].about, "Night shift, line.json");
        assert_eq!(size.old().count(), 1);
    }
}
