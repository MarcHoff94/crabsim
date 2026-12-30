//! What a crabsim file from someone else waits with for the user's yes (ADR 0049, spec issue 478
//! F7): its texts for agents (`agent/`: their guidance, skills and profiles), which could tell the
//! user's agent what to do and a profile what to start, and its code's reading and writing of CSV
//! files beside the file, a folder that may be the user's downloads.
//!
//! crabsim remembers what was seen on this computer by its hash, in crabsim's home, whichever file
//! it lies in, so a changed text asks again and a copied or renamed file doesn't. Hashes are of what
//! the file really holds: those it states itself may be a stranger's. A text is seen with its path,
//! a skill as a whole.
//!
//! Code is seen while each file under `code/` and `libraries/` is, by what it holds alone. What crabsim on this computer
//! writes there is seen too, as long as all that was there before is (`CrabsimFile::put_in`), so
//! nobody is asked about their own work, and a stranger's code doesn't become the user's by a
//! change to it or by being built here.
//!
//! A models folder asks nothing: whoever works in one made it, as before.

use crate::contents::write_into;
use crate::crabsim_file::CrabsimFile;
use crate::defaults::{header_value, AGENTS_FILE, AGENT_FOLDER, SKILLS_FOLDER, SKILL_FILE};
use crate::error::{ErrorKind, OperationError};
use crate::profiles::{Profile, PROFILES_FOLDER};
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation, SkillOrigin};
use crabsim_model::{TreeFolder, CODE_FOLDER, LIBRARIES_FOLDER};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// The file in crabsim's home with the hash of everything seen, a line each: `code <hash>`.
const SEEN_FILE: &str = "seen.txt";

/// The folder in a file's work folder with its texts for agents that the user said yes to, where
/// an agent's own tools find them.
const TEXTS_FOLDER: &str = "agent-texts";

/// The most bytes of one file that are shown: a longer one isn't a text to read.
const SHOWN_BYTES: usize = 200_000;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<ListUnseen>(), entry::<AllowUnseen>()]
}

// ---------- What was seen on this computer ----------

/// What something was seen as: a yes to code is none to a text for agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum As {
    Text,
    Code,
}

impl As {
    fn line(self, hash: &str) -> String {
        format!("{} {hash}", match self { As::Text => "text", As::Code => "code" })
    }
}

/// What was seen on this computer.
pub(crate) struct Seen {
    file: PathBuf,
    /// As last read, with the file's size and time then.
    read: Mutex<(Option<(u64, SystemTime)>, HashSet<String>)>,
}

impl Seen {
    pub(crate) fn in_home(home: &Path) -> Seen {
        Seen { file: home.join(SEEN_FILE), read: Mutex::default() }
    }

    /// Whether every one of `hashes` was seen as `what`.
    pub(crate) fn has<'a>(&self, what: As, hashes: impl IntoIterator<Item = &'a String>) -> bool {
        let mut hashes = hashes.into_iter().peekable();
        if hashes.peek().is_none() {
            return true;
        }
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        // Another program may have added to it.
        let stamp = std::fs::metadata(&self.file).ok().and_then(|about| Some((about.len(), about.modified().ok()?)));
        if stamp.is_none() || read.0 != stamp {
            let lines = std::fs::read_to_string(&self.file).unwrap_or_default();
            *read = (stamp, lines.lines().map(str::to_string).collect());
        }
        hashes.all(|hash| read.1.contains(&what.line(hash)))
    }

    /// Remembers `hashes` as seen.
    pub(crate) fn add<'a>(&self, what: As, hashes: impl IntoIterator<Item = &'a String>) -> std::io::Result<()> {
        let new: String = hashes.into_iter().filter(|hash| !self.has(what, [*hash])).map(|hash| what.line(hash) + "\n").collect();
        if new.is_empty() {
            return Ok(());
        }
        if let Some(home) = self.file.parent() {
            std::fs::create_dir_all(home)?;
        }
        // In one write at the end, so what several programs add at once stays whole.
        std::fs::File::options().create(true).append(true).open(&self.file)?.write_all(new.as_bytes())
    }
}

// ---------- Code ----------

/// Whether the file at `path` in a project is of its code: what is built, and what it is built
/// from, but not a library's classes, which are read as a model is.
pub(crate) fn is_code(path: &str) -> bool {
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    let name = rest.rsplit('/').next().unwrap_or(rest);
    first.eq_ignore_ascii_case(CODE_FOLDER) || (first.eq_ignore_ascii_case(LIBRARIES_FOLDER) && !["library.json", "moves.json"].iter().any(|own| name.eq_ignore_ascii_case(own)))
}

/// The files of `file`'s code with their hashes.
fn code_in(file: &CrabsimFile) -> std::io::Result<Vec<(String, String)>> {
    let mut code = file.hashes_in(CODE_FOLDER)?;
    code.extend(file.hashes_in(LIBRARIES_FOLDER)?);
    code.retain(|(path, _)| is_code(path));
    Ok(code)
}

/// Whether all of `file`'s code was seen on this computer, so it may use the CSV files beside it.
/// Code that can't be read wasn't.
pub(crate) fn code_is_seen(file: &CrabsimFile) -> bool {
    code_in(file).is_ok_and(|code| file.seen().has(As::Code, code.iter().map(|(_, hash)| hash)))
}

/// Whether code in `bytes`, a built module or a source, may read or write CSV files: it can only
/// where it names one of the two functions for it.
fn names_csv(bytes: &[u8]) -> bool {
    [&b"read_csv"[..], b"write_csv"].iter().any(|name| bytes.windows(name.len()).any(|part| part == *name))
}

// ---------- Texts for agents ----------

/// What a text for agents is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    /// `agent/agents.md`, which every agent is given after the first message.
    Guidance,
    /// A skill, which an agent reads when its description fits what it does.
    Skill,
    /// An agent profile, whose first message, tools and MCP servers an agent started with it has.
    Profile,
    /// Any other file in `agent/`.
    Other,
}

/// One text for agents: a file, or a skill's folder.
struct Text {
    kind: TextKind,
    /// Its path in the project.
    path: String,
    /// Its files, each with its hash.
    files: Vec<(String, String)>,
}

impl Text {
    /// What the user says yes to: these files with these contents.
    fn hash(&self) -> String {
        together(&self.files)
    }
}

/// One hash of files and what they hold.
fn together(files: &[(String, String)]) -> String {
    crate::edit::hash(&files.iter().map(|(path, hash)| format!("{hash} {path}\n")).collect::<String>())
}

/// The texts for agents in `file`, seen or not, by path.
fn texts_in(file: &CrabsimFile) -> std::io::Result<Vec<Text>> {
    let mut texts: BTreeMap<String, Text> = BTreeMap::new();
    for (path, hash) in file.hashes_in(AGENT_FOLDER)? {
        // The names crabsim and harnesses look for, as they write them: in a crabsim file any
        // capitals are the same, on the disk they may not be.
        let own_names = [AGENT_FOLDER, AGENTS_FILE, SKILLS_FOLDER, SKILL_FILE, PROFILES_FOLDER];
        let parts: Vec<&str> = path.split('/').map(|part| own_names.into_iter().find(|name| name.eq_ignore_ascii_case(part)).unwrap_or(part)).collect();
        let path = parts.join("/");
        let (kind, own) = match parts[1..] {
            [AGENTS_FILE] => (TextKind::Guidance, path.clone()),
            [SKILLS_FOLDER, skill, _, ..] => (TextKind::Skill, format!("{AGENT_FOLDER}/{SKILLS_FOLDER}/{skill}")),
            [PROFILES_FOLDER, name] if name.ends_with(".md") => (TextKind::Profile, path.clone()),
            _ => (TextKind::Other, path.clone()),
        };
        texts.entry(own.clone()).or_insert_with(|| Text { kind, path: own, files: Vec::new() }).files.push((path, hash));
    }
    Ok(texts.into_values().collect())
}

fn is_seen(file: &CrabsimFile, text: &Text) -> bool {
    file.seen().has(As::Text, [&text.hash()])
}

/// How many of `file`'s texts for agents wait for the user's yes.
pub(crate) fn texts_waiting(file: &CrabsimFile) -> usize {
    texts_in(file).map_or(0, |texts| texts.iter().filter(|text| !is_seen(file, text)).count())
}

/// The texts for agents in `file` that the user said yes to, unpacked into its work folder, since
/// an agent is told where they are and reads them with its own tools. What can't be read or
/// unpacked is left out, so an agent works on without it.
pub(crate) fn texts_on_disk(file: &CrabsimFile) -> TreeFolder {
    let folder = file.work().join(TEXTS_FOLDER);
    if let Err(error) = unpack_texts(file, &folder) {
        log::warn!("the texts for agents in {} can't all be unpacked: {error}", file.path().display());
    }
    folder.into()
}

fn unpack_texts(file: &CrabsimFile, folder: &Path) -> std::io::Result<()> {
    let texts = texts_in(file)?;
    let seen: Vec<String> = texts.iter().filter(|text| is_seen(file, text)).flat_map(|text| text.files.iter().map(|(path, _)| path.clone())).collect();
    for there in crate::contents::files_of(&folder.into()) {
        if !seen.contains(&there) {
            std::fs::remove_file(folder.join(there))?;
        }
    }
    let mut changed = Vec::new();
    for path in seen {
        let bytes = file.read(&path)?;
        if std::fs::read(folder.join(&path)).ok().as_ref() != Some(&bytes) {
            changed.push((path, bytes));
        }
    }
    if changed.is_empty() { Ok(()) } else { write_into(folder, &changed) }
}

// ---------- list_unseen ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListUnseenInput {}

/// A file of a text for agents.
#[derive(Serialize, JsonSchema)]
pub struct UnseenFile {
    /// Its path in the project.
    pub file: String,
    pub size: u64,
    /// What it says, all of it. Left out for one that is no text or longer than 200,000 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A text for agents that waits for the user's yes.
#[derive(Serialize, JsonSchema)]
pub struct UnseenText {
    pub kind: TextKind,
    /// The skill's or profile's name, or the file's.
    pub name: String,
    /// A skill's or profile's own description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub files: Vec<UnseenFile>,
    /// For a profile, each command it starts on this computer: its agent's, where it gives one,
    /// and its MCP servers'.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<String>,
    /// What allow_unseen is given to say yes to exactly this.
    pub hash: String,
}

/// Code that may read and write CSV files beside the crabsim file, once the user says yes.
#[derive(Serialize, JsonSchema)]
pub struct UnseenCode {
    /// The files of it that name CSV files' functions, by their paths in the project.
    pub files: Vec<String>,
    /// The folder it would read and write CSV files in, and the folders in that.
    pub folder: String,
    /// What allow_unseen is given to say yes to all code as it is.
    pub hash: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ListUnseenOutput {
    /// Texts for agents, which no agent gets before the user's yes.
    pub texts: Vec<UnseenText>,
    /// Left out when all code was seen, or none of it uses CSV files. Until the yes its runs read
    /// what the crabsim file kept of a CSV file, if it did, and write none beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<UnseenCode>,
}

fn cant_be_read(error: std::io::Error) -> OperationError {
    OperationError::run_error(format!("the crabsim file can't be read: {error}"))
}

fn unseen(file: &CrabsimFile) -> Result<ListUnseenOutput, OperationError> {
    let mut texts = Vec::new();
    for text in texts_in(file).map_err(cant_be_read)?.into_iter().filter(|text| !is_seen(file, text)) {
        texts.push(shown(file, &text).map_err(cant_be_read)?);
    }
    let code = if code_is_seen(file) { None } else { unseen_code(file).map_err(cant_be_read)? };
    Ok(ListUnseenOutput { texts, code })
}

fn shown(file: &CrabsimFile, text: &Text) -> std::io::Result<UnseenText> {
    let mut files = Vec::new();
    for (path, _) in &text.files {
        let bytes = file.read(path)?;
        files.push(UnseenFile { file: path.clone(), size: bytes.len() as u64, text: String::from_utf8(bytes).ok().filter(|text| text.len() <= SHOWN_BYTES) });
    }
    let called = text.path.rsplit('/').next().unwrap_or(&text.path);
    let of = |name: &str| files.iter().find(|file| file.file == name).and_then(|file| file.text.as_deref());
    let (mut name, mut description, mut starts) = (called.to_string(), None, Vec::new());
    match text.kind {
        TextKind::Skill => {
            let skill = of(&format!("{}/{SKILL_FILE}", text.path)).unwrap_or_default();
            name = header_value(skill, "name").filter(|name| !name.is_empty()).unwrap_or(name);
            description = header_value(skill, "description");
        }
        TextKind::Profile => {
            let profile = Profile::read(of(&text.path).unwrap_or_default(), called.trim_end_matches(".md"), SkillOrigin::Folder, None);
            starts.extend(profile.agent);
            // Not their environment's values, which may be the sender's own.
            starts.extend(profile.mcp_servers.iter().map(|server| std::iter::once(&server.command).chain(&server.args).map(String::as_str).collect::<Vec<_>>().join(" ")));
            (name, description) = (profile.name, Some(profile.description));
        }
        TextKind::Guidance | TextKind::Other => {}
    }
    Ok(UnseenText { kind: text.kind, name, description: description.filter(|said| !said.is_empty()), files, starts, hash: text.hash() })
}

fn unseen_code(file: &CrabsimFile) -> std::io::Result<Option<UnseenCode>> {
    let code = code_in(file)?;
    let mut files = Vec::new();
    for (path, _) in &code {
        if names_csv(&file.read(path)?) {
            files.push(path.clone());
        }
    }
    let folder = file.path().parent().map_or_else(String::new, crate::defaults::plain);
    Ok((!files.is_empty()).then(|| UnseenCode { files, folder, hash: together(&code) }))
}

pub struct ListUnseen;

impl Operation for ListUnseen {
    const NAME: &'static str = "list_unseen";
    const DESCRIPTION: &'static str = "For the user: what a crabsim file brings that this computer hasn't seen and that waits for the user's yes (allow_unseen): texts for agents in full, and code that reads or writes CSV files beside the file. Nothing for a models folder.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = ListUnseenInput;
    type Output = ListUnseenOutput;

    fn run(catalogue: &Catalogue, _: ListUnseenInput) -> Result<ListUnseenOutput, OperationError> {
        catalogue.folder().file().map_or(Ok(ListUnseenOutput { texts: Vec::new(), code: None }), |file| unseen(file))
    }
}

// ---------- allow_unseen ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AllowUnseenInput {
    /// The `hash` of each text for agents to allow, as list_unseen gave it.
    #[serde(default)]
    pub texts: Vec<String>,
    /// The code's `hash`, as list_unseen gave it, to let it read and write CSV files.
    pub code: Option<String>,
}

pub struct AllowUnseen;

impl Operation for AllowUnseen {
    const NAME: &'static str = "allow_unseen";
    const DESCRIPTION: &'static str = "For the user: says yes to what list_unseen showed, by its hashes. Agents started from then on get those texts, and code reads and writes CSV files beside the crabsim file. This computer remembers it, in whichever file the same lies; what changes is asked about again. Answers what still waits.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = AllowUnseenInput;
    type Output = ListUnseenOutput;

    fn run(catalogue: &Catalogue, input: AllowUnseenInput) -> Result<ListUnseenOutput, OperationError> {
        let another = || OperationError::new(ErrorKind::Conflict, "that isn't what waits for a yes now: it changed, or was allowed already. Look at list_unseen again");
        let Some(file) = catalogue.folder().file() else {
            return Err(OperationError::invalid_input("nothing in a models folder waits for a yes, only what a crabsim file brings"));
        };
        // Everything is found before anything is allowed.
        let texts = texts_in(file).map_err(cant_be_read)?;
        if input.texts.iter().any(|hash| !texts.iter().any(|text| text.hash() == *hash)) {
            return Err(another());
        }
        let code = match input.code {
            None => Vec::new(),
            Some(hash) => Some(code_in(file).map_err(cant_be_read)?).filter(|code| together(code) == hash).ok_or_else(another)?,
        };
        let failed = |error: std::io::Error| OperationError::run_error(format!("your yes can't be kept in crabsim's folder: {error}"));
        file.seen().add(As::Text, &input.texts).map_err(failed)?;
        file.seen().add(As::Code, code.iter().map(|(_, hash)| hash)).map_err(failed)?;
        unseen(file)
    }
}
