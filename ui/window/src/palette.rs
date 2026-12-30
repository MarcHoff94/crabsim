//! The command palette (spec issue 297, PR 6): one field over the canvas that finds an object, a
//! class, a command with its key, or a result, by a loose match on its name, so the window's
//! commands and keys can be found without knowing them. Ctrl K or the top bar's search field
//! opens it; Enter does the first entry; text starting with `:` is a command line. Plain Rust,
//! tested without a window.

use crate::figures;
use crate::keys::{Command, Prefill, PromptKind};
use crate::view::Results;
use crabsim::figures::Figure;

/// The entries the palette lists at most.
pub const SHOWN: usize = 12;

/// What kind of thing an entry is, which the palette shows beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Result,
    Command,
    Object,
    Class,
    Code,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Result => "result",
            Kind::Command => "command",
            Kind::Object => "object",
            Kind::Class => "class",
            Kind::Code => "code",
        }
    }
}

/// What choosing an entry does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Selects the object with this id and shows it.
    Select(u32),
    /// Opens the class's window.
    OpenClass(String),
    /// Does what the key does.
    Do(Command),
    /// Opens the command line begun with this text.
    Line(String),
    /// Opens this prompt empty, as its key does.
    Prompt(PromptKind),
    /// Selects the object with this id and shows the dock's Results.
    Results(u32),
    /// Opens a panel or window no key opens.
    Open(Opening),
    /// Opens a source file's code window (spec issue 339, F2).
    OpenCode(crate::code_window::CodeKey),
}

/// What the palette opens that no key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    Settings,
    Layout,
    /// Settings, which lists them.
    LibraryFolders,
    /// The window for a new MCP server, from Settings.
    NewMcpServer,
    Paths,
    Performance,
    File(OfFile),
}

/// What the File menu has for the project's file, of what the palette finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfFile {
    New,
    Open,
    FromFolder,
    Save,
    SaveCopy,
    Share,
    Size,
    Readable,
}

/// One thing the palette can find.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    /// What it is found by and shown as.
    pub title: String,
    /// A few words more: an object's class, a result's figure.
    pub detail: String,
    /// The key that does the same, for a command.
    pub key: Option<&'static str>,
    pub action: Action,
}

impl Entry {
    fn of_file(title: &str, detail: &str, key: Option<&'static str>, what: OfFile) -> Entry {
        Entry { kind: Kind::Command, title: title.to_string(), detail: detail.to_string(), key, action: Action::Open(Opening::File(what)) }
    }

    fn command(title: &str, key: &'static str, command: Command) -> Entry {
        Entry { kind: Kind::Command, title: title.to_string(), detail: String::new(), key: Some(key), action: Action::Do(command) }
    }
}

/// The window's commands, each with its key, in the order the palette shows them with nothing
/// typed. The `t` keys are the ones today's window reads.
pub fn commands() -> Vec<Entry> {
    let mut entries = vec![
        Entry::command("Start or halt the run", "Space", Command::StartOrHalt),
        Entry::command("Step forward", "x", Command::StepForward(1)),
        Entry::command("Step back", "y", Command::StepBack(1)),
        Entry::command("Reset the run", "R", Command::Reset),
        Entry::command("Go to a time", "gt", Command::GoTo),
        Entry::command("Faster", "+", Command::Faster),
        Entry::command("Slower", "-", Command::Slower),
        Entry::command("Animate on or off", "a", Command::Animate),
        Entry::command("Names and annotations", "i", Command::Labels),
        Entry::command("Fit the model", "0", Command::Fit),
        Entry::command("Centre on the selection", "zz", Command::Centre),
        Entry::command("Study", "t1", Command::Tab(1)),
        Entry::command("Models", "t2", Command::Tab(2)),
        Entry::command("Libraries", "t3", Command::Tab(3)),
        Entry::command("History", "t4", Command::Tab(4)),
        Entry::command("What the model must do", "t5", Command::Tab(5)),
        Entry::command("Results", "t6", Command::Tab(6)),
        Entry::command("Runs", "t7", Command::Tab(7)),
        Entry::command("Log", "t8", Command::Tab(8)),
        Entry::command("Chat", "t9", Command::Tab(9)),
        Entry { kind: Kind::Command, title: "Layout and drawings".to_string(), detail: "a DXF under the model".to_string(), key: None, action: Action::Open(Opening::Layout) },
        Entry { kind: Kind::Command, title: "Settings and agents".to_string(), detail: "the gear at the rail's foot".to_string(), key: None, action: Action::Open(Opening::Settings) },
        Entry { kind: Kind::Command, title: "Library folders".to_string(), detail: "libraries shared with others".to_string(), key: None, action: Action::Open(Opening::LibraryFolders) },
        Entry { kind: Kind::Command, title: "Add an MCP server".to_string(), detail: "more tools for the chat's agents".to_string(), key: None, action: Action::Open(Opening::NewMcpServer) },
        Entry { kind: Kind::Command, title: "Paths settings".to_string(), detail: "routes, weights and strategies".to_string(), key: None, action: Action::Open(Opening::Paths) },
        Entry { kind: Kind::Command, title: "Performance".to_string(), detail: "what the model's code cost".to_string(), key: None, action: Action::Open(Opening::Performance) },
        Entry::of_file("New crabsim file", "", Some("Ctrl N"), OfFile::New),
        Entry::of_file("Open a crabsim file", "", Some("Ctrl O"), OfFile::Open),
        Entry::of_file("Open a models folder", "makes a crabsim file of it", None, OfFile::FromFolder),
        Entry::of_file("Save", "what waits to be saved", Some("Ctrl S"), OfFile::Save),
        Entry::of_file("Save a copy", "the whole file under another name", None, OfFile::SaveCopy),
        Entry::of_file("Share a copy", "for someone else, without the undo history", None, OfFile::Share),
        Entry::of_file("Size of the file", "and making it smaller", None, OfFile::Size),
        Entry::of_file("Readable folder", "each save as plain files, such as for Git", None, OfFile::Readable),
        Entry::command("Show or hide the chat", "C", Command::ToggleChat),
        Entry::command("Open the selection's window", "w", Command::OpenWindow),
        Entry::command("Close every object window", "gW", Command::CloseAllWindows),
        Entry::command("Next open window", "gw", Command::NextWindow(None)),
        Entry::command("Add an object", "p", Command::Prefill(Prefill::Add)),
        Entry::command("Connect from the selection", "c", Command::Prefill(Prefill::Connect)),
        Entry::command("Rename the selection", "r", Command::Prefill(Prefill::Rename)),
        Entry::command("Delete the selection", "d", Command::Delete),
        Entry::command("Undo", "u", Command::Undo(1)),
        Entry::command("Redo", "Ctrl+R", Command::Redo(1)),
        Entry { kind: Kind::Command, title: "Search by name".to_string(), detail: String::new(), key: Some("/"), action: Action::Prompt(PromptKind::Search) },
        Entry { kind: Kind::Command, title: "Go to a value".to_string(), detail: String::new(), key: Some("e"), action: Action::Prompt(PromptKind::Edit) },
        Entry { kind: Kind::Command, title: "Open a model file".to_string(), detail: String::new(), key: Some("o"), action: Action::Prompt(PromptKind::Open) },
        Entry { kind: Kind::Command, title: "Command line".to_string(), detail: String::new(), key: Some(":"), action: Action::Prompt(PromptKind::Command) },
        Entry::command("Keys", "?", Command::Help),
    ];
    // Each line the command line takes, begun.
    for verb in crabsim_catalogue::commands::VERBS {
        entries.push(Entry { kind: Kind::Command, title: format!(":{verb}"), detail: "a command line".to_string(), key: None, action: Action::Line(format!("{verb} ")) });
    }
    entries
}

/// An object as the palette finds it: its id, name and class.
pub struct Placed<'a> {
    pub id: u32,
    pub name: &'a str,
    pub class: &'a str,
}

/// Every entry: the results at shown time first, then the commands, the objects and the classes,
/// the order the palette shows them in with nothing typed. Each class is its path and the name
/// that tells it apart (`libraries::names_apart`), found by the name and shown with the path.
pub fn entries(objects: &[Placed], classes: &[(&str, &str)], results: Option<&Results>) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Some(results) = results {
        let id_of = |name: &str| objects.iter().find(|placed| placed.name == name).map(|placed| placed.id);
        if let Some(bottleneck) = &results.bottleneck
            && let Some(id) = id_of(&bottleneck.instance)
        {
            entries.push(Entry {
                kind: Kind::Result,
                title: format!("Bottleneck: {}", bottleneck.instance),
                detail: format!("full_or_interrupted_share {}", figures::share(bottleneck.full_or_interrupted_share)),
                key: None,
                action: Action::Results(id),
            });
        }
        for drain in &results.drains {
            let figure = |figure: Figure| format!("{} of {}", figure.name(), drain.name);
            let (title, detail) = match drain.throughput_per_hour {
                Some(per_hour) => (figure(Figure::ThroughputPerHour), figures::value_text(Figure::ThroughputPerHour, per_hour)),
                None => (figure(Figure::MusIn), drain.mus_in.to_string()),
            };
            entries.push(Entry { kind: Kind::Result, title, detail, key: None, action: Action::Results(drain.id) });
        }
        for station in &results.stations {
            entries.push(Entry { kind: Kind::Result, title: format!("{} of {}", Figure::WorkingShare.name(), station.name), detail: figures::share(station.busy), key: None, action: Action::Results(station.id) });
        }
    }
    entries.extend(commands());
    for placed in objects {
        entries.push(Entry { kind: Kind::Object, title: placed.name.to_string(), detail: placed.class.to_string(), key: None, action: Action::Select(placed.id) });
    }
    for (path, name) in classes {
        let detail = if path == name { String::new() } else { path.to_string() };
        entries.push(Entry { kind: Kind::Class, title: name.to_string(), detail, key: None, action: Action::OpenClass(path.to_string()) });
    }
    entries
}

/// The source files of the user code, each opening its code window: found by module and path,
/// such as `seat_marriage/src/lib.rs`.
pub fn code_entries(files: &[crate::code_window::CodeKey]) -> Vec<Entry> {
    files.iter().map(|key| Entry { kind: Kind::Code, title: key.place(), detail: key.whose().to_string(), key: None, action: Action::OpenCode(key.clone()) }).collect()
}

/// How well `typed` matches `title`, higher better, or none when its letters aren't all in the
/// title in order. Case doesn't count. The title beginning with it counts most, then its letters
/// falling at the starts of words and next to each other, then a shorter title.
pub fn score(typed: &str, title: &str) -> Option<i32> {
    let typed: Vec<char> = typed.trim().to_lowercase().chars().filter(|letter| !letter.is_whitespace()).collect();
    if typed.is_empty() {
        return Some(0);
    }
    let letters: Vec<char> = title.to_lowercase().chars().collect();
    let mut score = 0;
    let mut next = 0;
    let mut last: Option<usize> = None;
    for (at, letter) in letters.iter().enumerate() {
        if next == typed.len() {
            break;
        }
        if *letter != typed[next] {
            continue;
        }
        let word_start = at == 0 || !letters[at - 1].is_alphanumeric();
        if word_start {
            score += 8;
        }
        if last.is_some_and(|last| last + 1 == at) {
            score += 5;
        }
        last = Some(at);
        next += 1;
    }
    if next < typed.len() {
        return None;
    }
    let typed: String = typed.iter().collect();
    if title.to_lowercase().starts_with(&typed) {
        score += 50;
    } else if title.to_lowercase().contains(&typed) {
        score += 20;
    }
    Some(score * 4 - letters.len() as i32)
}

/// The entries matching `typed`, best first, at most `SHOWN`, as indices into `entries`. With
/// nothing typed, the first `SHOWN` in their own order. Text starting with `:` matches nothing:
/// it is a command line.
pub fn ranked(entries: &[Entry], typed: &str) -> Vec<usize> {
    if typed.trim_start().starts_with(':') {
        return Vec::new();
    }
    if typed.trim().is_empty() {
        return (0..entries.len().min(SHOWN)).collect();
    }
    let mut found: Vec<(i32, usize)> = entries.iter().enumerate().filter_map(|(at, entry)| Some((best_of(typed, entry)?, at))).collect();
    // Best first; the entries' own order among equals, so results before objects of a name.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().take(SHOWN).map(|(_, at)| at).collect()
}

/// An entry's score, by its title or by its key exactly.
fn best_of(typed: &str, entry: &Entry) -> Option<i32> {
    let by_key = entry.key.filter(|key| key.eq_ignore_ascii_case(typed.trim())).map(|_| 1_000);
    by_key.max(score(typed, &entry.title))
}

/// The palette while it is open: what is typed and which entry Enter would do.
#[derive(Debug, Default, Clone)]
pub struct Palette {
    open: bool,
    pub text: String,
    chosen: usize,
    /// Opened since the window last asked: the click that opened it isn't one outside it.
    fresh: bool,
}

/// What Enter in the palette asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Enter {
    /// The entry's action.
    Act(Action),
    /// The command line, begun with the text after `:`.
    Line(String),
    Nothing,
}

impl Palette {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens it empty, or closes it if it is open, as Ctrl K does.
    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open = true;
            self.text.clear();
            self.chosen = 0;
            self.fresh = true;
        }
    }

    /// Whether it opened since this was last asked, for the frame it opened in.
    pub fn just_opened(&mut self) -> bool {
        std::mem::take(&mut self.fresh)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.text.clear();
        self.chosen = 0;
    }

    /// The entry Enter would do, of those listed.
    pub fn chosen(&self, listed: usize) -> usize {
        self.chosen.min(listed.saturating_sub(1))
    }

    /// The text changed: the first entry is chosen again.
    pub fn typed(&mut self) {
        self.chosen = 0;
    }

    /// Up or Down through the `listed` entries, going round.
    pub fn step(&mut self, down: bool, listed: usize) {
        if listed == 0 {
            return;
        }
        let at = self.chosen(listed);
        self.chosen = if down { (at + 1) % listed } else { (at + listed - 1) % listed };
    }

    /// Enter: the chosen entry of `listed` (indices into `entries`), or the command line when the
    /// text starts with `:`. Either way the palette closes, unless there was nothing to do.
    pub fn enter(&mut self, entries: &[Entry], listed: &[usize]) -> Enter {
        let asked = if let Some(line) = self.text.trim_start().strip_prefix(':') {
            Enter::Line(line.to_string())
        } else {
            match listed.get(self.chosen(listed.len())) {
                Some(&at) => Enter::Act(entries[at].action.clone()),
                None => Enter::Nothing,
            }
        };
        if asked != Enter::Nothing {
            self.close();
        }
        asked
    }
}
