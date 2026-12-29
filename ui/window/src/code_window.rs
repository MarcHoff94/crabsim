//! The code window (spec issue 339, F2; ADR 0040): one floating window per source file of the
//! user code in the models folder, read-only, with line numbers, folding, go to line, Open in my
//! editor, Build and the build's errors at their lines. Editing stays with agents and the user's
//! own editor. Plain Rust, tested without a window: the window reads the file through `get_code`,
//! builds through `build_code`, highlights and draws what this works out.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A source file the window can show: which module, where that module is, and the file in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CodeKey {
    pub module: String,
    /// The open model's own, in `code/models/<model>/`, rather than shared in `code/`.
    pub own: bool,
    /// A library's version, in `code/lib/<module>/v<N>/`.
    pub version: Option<u32>,
    /// The file's path inside the module's folder, such as `src/lib.rs`.
    pub file: String,
}

impl CodeKey {
    /// The file's own name, the last part of its path, as the window's title and bar say it.
    pub fn name(&self) -> &str {
        self.file.rsplit('/').next().unwrap_or(&self.file)
    }

    /// Where it is, as the line under the title says it: `seat_marriage/src/lib.rs`, with a
    /// library's version.
    pub fn place(&self) -> String {
        match self.version {
            Some(version) => format!("{} v{version}/{}", self.module, self.file),
            None => format!("{}/{}", self.module, self.file),
        }
    }

    /// Whose code it is, in words.
    pub fn whose(&self) -> &'static str {
        match (self.own, self.version) {
            (_, Some(_)) => "a library's",
            (true, None) => "the model's own",
            (false, None) => "shared by the folder's models",
        }
    }

    /// The file's path relative to the models folder, given the open model's path for its own
    /// code.
    pub fn relative_path(&self, model: Option<&str>) -> Option<String> {
        let folder = match (self.own, self.version) {
            (_, Some(version)) => format!("{}/v{version}", crabsim_model::library_folder(&self.module)),
            (true, None) => format!("{}/{}", crabsim_model::model_code_folder(model?), self.module),
            (false, None) => format!("{}/{}", crabsim_model::CODE_FOLDER, self.module),
        };
        Some(format!("{folder}/{}", self.file))
    }

    /// Only a model's own modules are built from the window, as `build_code` builds them.
    pub fn buildable(&self) -> bool {
        self.own && self.version.is_none()
    }

    pub fn language(&self) -> Language {
        Language::of(&self.file)
    }
}

/// What a file is written in, by its extension, for highlighting and folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Toml,
    Plain,
}

impl Language {
    pub fn of(file: &str) -> Language {
        match Path::new(file).extension().and_then(|extension| extension.to_str()).map(str::to_ascii_lowercase).as_deref() {
            Some("rs") => Language::Rust,
            Some("toml") | Some("lock") => Language::Toml,
            _ => Language::Plain,
        }
    }

    /// The name a highlighter knows it by, its usual extension.
    pub fn extension(self) -> &'static str {
        match self {
            Language::Rust => "rs",
            Language::Toml => "toml",
            Language::Plain => "txt",
        }
    }
}

/// Lines that fold together: `first` keeps showing, the lines after it up to and with `last` hide.
/// Lines count from 0 here, as they are kept; the window shows them from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    pub first: usize,
    pub last: usize,
}

impl Fold {
    /// How many lines folding it hides.
    pub fn hidden(&self) -> usize {
        self.last - self.first
    }
}

/// Where `lines` fold, sorted by first line: in Rust each bracket pair, `{}`, `()` or `[]`, that
/// opens on one line and closes on a later one, outside strings, characters and comments, a run
/// of three or more comment lines, and a run of two or more `use` lines; in TOML each table up to
/// the next. At most one fold starts on a line, the longest.
pub fn folds(lines: &[&str], language: Language) -> Vec<Fold> {
    let mut found = match language {
        Language::Rust => rust_folds(lines),
        Language::Toml => toml_folds(lines),
        Language::Plain => Vec::new(),
    };
    found.sort_by(|a, b| a.first.cmp(&b.first).then(b.last.cmp(&a.last)));
    found.dedup_by_key(|fold| fold.first);
    found
}

fn rust_folds(lines: &[&str]) -> Vec<Fold> {
    let mut found = Vec::new();
    let mut open: Vec<(char, usize)> = Vec::new();
    // Nested block comments, and a string running over lines (raw ones with their hashes).
    let mut comment_depth = 0usize;
    let mut in_string: Option<Option<usize>> = None;
    for (number, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            let here = chars[at];
            let next = chars.get(at + 1).copied();
            if comment_depth > 0 {
                if here == '*' && next == Some('/') {
                    comment_depth -= 1;
                    at += 2;
                } else if here == '/' && next == Some('*') {
                    comment_depth += 1;
                    at += 2;
                } else {
                    at += 1;
                }
                continue;
            }
            if let Some(hashes) = in_string {
                match hashes {
                    None if here == '\\' => at += 2,
                    None if here == '"' => {
                        in_string = None;
                        at += 1;
                    }
                    Some(count) if here == '"' && chars[at + 1..].iter().take(count).filter(|&&hash| hash == '#').count() == count => {
                        in_string = None;
                        at += 1 + count;
                    }
                    _ => at += 1,
                }
                continue;
            }
            match here {
                '/' if next == Some('/') => break,
                '/' if next == Some('*') => {
                    comment_depth += 1;
                    at += 2;
                }
                '"' => {
                    in_string = Some(None);
                    at += 1;
                }
                'r' if (next == Some('"') || next == Some('#')) && (at == 0 || !is_word(chars[at - 1])) => {
                    let hashes = chars[at + 1..].iter().take_while(|&&hash| hash == '#').count();
                    if chars.get(at + 1 + hashes) == Some(&'"') {
                        in_string = Some(Some(hashes));
                        at += 2 + hashes;
                    } else {
                        at += 1;
                    }
                }
                '\'' => {
                    // A character, `'a'` or `'\n'`, and not a lifetime, `'a`.
                    if next == Some('\\') {
                        at += 2;
                        while at < chars.len() && chars[at] != '\'' {
                            at += 1;
                        }
                        at += 1;
                    } else if chars.get(at + 2) == Some(&'\'') {
                        at += 3;
                    } else {
                        at += 1;
                    }
                }
                '{' | '(' | '[' => {
                    open.push((here, number));
                    at += 1;
                }
                '}' | ')' | ']' => {
                    let opening = match here {
                        '}' => '{',
                        ')' => '(',
                        _ => '[',
                    };
                    if let Some(index) = open.iter().rposition(|(kind, _)| *kind == opening) {
                        let (_, first) = open[index];
                        open.truncate(index);
                        if number > first {
                            found.push(Fold { first, last: number });
                        }
                    }
                    at += 1;
                }
                _ => at += 1,
            }
        }
    }
    found.extend(runs(lines, |line| line.trim_start().starts_with("//"), 3));
    found.extend(runs(lines, |line| line.trim_start().starts_with("use ") || line.trim_start().starts_with("pub use "), 2));
    found
}

fn is_word(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// Each run of at least `least` lines that `belongs` takes, as a fold.
fn runs(lines: &[&str], belongs: impl Fn(&str) -> bool, least: usize) -> Vec<Fold> {
    let mut found = Vec::new();
    let mut start = None;
    for number in 0..=lines.len() {
        let inside = lines.get(number).is_some_and(|line| belongs(line));
        match (inside, start) {
            (true, None) => start = Some(number),
            (false, Some(first)) => {
                if number - first >= least {
                    found.push(Fold { first, last: number - 1 });
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

fn toml_folds(lines: &[&str]) -> Vec<Fold> {
    let tables: Vec<usize> = lines.iter().enumerate().filter(|(_, line)| line.trim_start().starts_with('[')).map(|(number, _)| number).collect();
    let mut found = Vec::new();
    for (index, &first) in tables.iter().enumerate() {
        let mut last = tables.get(index + 1).map_or(lines.len(), |next| *next) - 1;
        while last > first && lines[last].trim().is_empty() {
            last -= 1;
        }
        if last > first {
            found.push(Fold { first, last });
        }
    }
    found
}

/// A build's error or warning at a line of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// The file it is in, inside the module's folder, as the compiler names it.
    pub file: Option<String>,
    /// From 1, as the compiler counts.
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub error: bool,
    pub message: String,
}

impl Problem {
    /// From one of `build_code`'s problems.
    pub fn from_built(problem: &serde_json::Value) -> Problem {
        Problem {
            file: problem["file"].as_str().map(|file| file.replace('\\', "/")),
            line: problem["line"].as_u64().map(|line| line as usize),
            column: problem["column"].as_u64().map(|column| column as usize),
            error: problem["level"].as_str() != Some("warning"),
            message: problem["message"].as_str().unwrap_or_default().to_string(),
        }
    }

    /// Where it is and what it says, in one line.
    pub fn words(&self) -> String {
        let kind = if self.error { "error" } else { "warning" };
        match (&self.file, self.line) {
            (Some(file), Some(line)) => format!("{file}:{line}: {kind}: {}", self.message),
            _ => format!("{kind}: {}", self.message),
        }
    }
}

/// What the last Build of a module from the window gave.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub built: bool,
    pub problems: Vec<Problem>,
    /// The functions hooks can name, when it built.
    pub functions: Vec<String>,
}

impl Built {
    /// From one module of `build_code`'s answer.
    pub fn from_answer(module: &serde_json::Value) -> Built {
        Built {
            built: module["built"].as_bool().unwrap_or(false),
            problems: module["problems"].as_array().into_iter().flatten().map(Problem::from_built).collect(),
            functions: module["functions"].as_array().into_iter().flatten().filter_map(|function| function.as_str()).map(str::to_string).collect(),
        }
    }

    /// The build in a few words: built, with how many warnings, or how many errors.
    pub fn words(&self) -> String {
        let errors = self.problems.iter().filter(|problem| problem.error).count();
        let warnings = self.problems.len() - errors;
        let warned = match warnings {
            0 => String::new(),
            1 => ", 1 warning".to_string(),
            many => format!(", {many} warnings"),
        };
        if self.built {
            let functions = match self.functions.len() {
                1 => "1 function".to_string(),
                many => format!("{many} functions"),
            };
            format!("Built: {functions}{warned}")
        } else if errors == 0 {
            format!("Didn't build{warned}")
        } else {
            format!("Didn't build: {errors} error{}{warned}", if errors == 1 { "" } else { "s" })
        }
    }

    /// Its problems in `file`, by line from 1, and those at no line of any file.
    pub fn problems_in<'a>(&'a self, file: &'a str) -> impl Iterator<Item = &'a Problem> + 'a {
        self.problems.iter().filter(move |problem| problem.file.as_deref() == Some(file))
    }
}

/// Why a Build from the window didn't run.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildRefused {
    /// Rust isn't installed and the user hasn't allowed installing it: the window asks.
    RustNotAllowed,
    /// Anything else, in crabsim's words.
    Said(String),
}

impl BuildRefused {
    pub fn words(&self) -> String {
        match self {
            BuildRefused::RustNotAllowed => "Rust, which builds code, isn't installed yet. Allow crabsim to install it (about 190 MB)?".to_string(),
            BuildRefused::Said(why) => format!("Build refused: {why}"),
        }
    }
}

/// One source file's window.
#[derive(Debug, Clone)]
pub struct CodeWindow {
    pub key: CodeKey,
    /// Its number among the windows opened while crabsim runs, which names its egui window and
    /// its button on the window bar.
    pub id: u64,
    text: String,
    /// Each line's bytes in `text`, without its line ending.
    lines: Vec<Range<usize>>,
    folds: Vec<Fold>,
    /// The first lines of the folds folded.
    folded: BTreeSet<usize>,
    /// Why the file couldn't be read, shown in place of its lines.
    pub unread: Option<String>,
    /// Filling the canvas's area, as an object window does.
    pub maximized: bool,
    /// Given its first place on the canvas.
    pub placed: bool,
    /// The go to line field's text.
    pub go_to: String,
    /// A line to bring into view next frame, from 0.
    pub scroll_to: Option<usize>,
    /// The line gone to last, from 0, marked until another is.
    pub marked: Option<usize>,
    /// What the last thing done in the window did or why it was refused, under its buttons.
    pub note: Option<(String, bool)>,
    /// A Build was refused because Rust isn't allowed: the window offers to allow it.
    pub wants_rust: bool,
}

impl CodeWindow {
    pub fn new(key: CodeKey, id: u64, read: Result<String, String>) -> CodeWindow {
        let mut window = CodeWindow {
            key,
            id,
            text: String::new(),
            lines: Vec::new(),
            folds: Vec::new(),
            folded: BTreeSet::new(),
            unread: None,
            maximized: false,
            placed: false,
            go_to: String::new(),
            scroll_to: None,
            marked: None,
            note: None,
            wants_rust: false,
        };
        window.read(read);
        window
    }

    /// Takes the file's text, read again: folds still there stay folded, ones gone are dropped.
    pub fn read(&mut self, read: Result<String, String>) {
        match read {
            Ok(text) => {
                self.unread = None;
                if text == self.text && !self.lines.is_empty() {
                    return;
                }
                let folded_lines: Vec<String> = self.folded.iter().map(|&first| self.line(first).to_string()).collect();
                self.text = text;
                self.lines = line_ranges(&self.text);
                let lines: Vec<&str> = self.lines.iter().map(|range| &self.text[range.clone()]).collect();
                self.folds = folds(&lines, self.key.language());
                self.folded = self.folds.iter().filter(|fold| folded_lines.iter().any(|line| line == lines[fold.first])).map(|fold| fold.first).collect();
                self.marked = self.marked.filter(|&line| line < self.lines.len());
            }
            Err(why) => self.unread = Some(why),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `number`'s text, from 0.
    pub fn line(&self, number: usize) -> &str {
        self.lines.get(number).map_or("", |range| &self.text[range.clone()])
    }

    /// Each line's bytes in the text.
    pub fn line_ranges(&self) -> &[Range<usize>] {
        &self.lines
    }

    pub fn folds(&self) -> &[Fold] {
        &self.folds
    }

    /// The fold starting at line `first`, from 0.
    pub fn fold_at(&self, first: usize) -> Option<Fold> {
        self.folds.iter().find(|fold| fold.first == first).copied()
    }

    pub fn is_folded(&self, first: usize) -> bool {
        self.folded.contains(&first)
    }

    /// Folds or unfolds the fold starting at line `first`.
    pub fn toggle(&mut self, first: usize) {
        if self.fold_at(first).is_none() {
            return;
        }
        if !self.folded.remove(&first) {
            self.folded.insert(first);
        }
    }

    /// Folds every fold, so the file shows its outermost items one a line.
    pub fn fold_all(&mut self) {
        self.folded = self.folds.iter().map(|fold| fold.first).collect();
    }

    pub fn unfold_all(&mut self) {
        self.folded.clear();
    }

    /// The lines that show, from 0, in order: every line not inside a folded fold. A folded fold's
    /// first line shows, standing for it.
    pub fn rows(&self) -> Vec<usize> {
        let mut rows = Vec::with_capacity(self.lines.len());
        let mut number = 0;
        while number < self.lines.len() {
            rows.push(number);
            number = match self.fold_at(number) {
                Some(fold) if self.folded.contains(&number) => fold.last + 1,
                _ => number + 1,
            };
        }
        rows
    }

    /// Unfolds every fold hiding line `number`, from 0.
    pub fn reveal(&mut self, number: usize) {
        let hiding: Vec<usize> = self.folds.iter().filter(|fold| fold.first < number && number <= fold.last).map(|fold| fold.first).collect();
        for first in hiding {
            self.folded.remove(&first);
        }
    }

    /// Goes to the line typed in the go to field, `42` or `42:7`: unfolds what hides it, marks it
    /// and brings it into view. Gives the line, from 1. Refused, saying why, for anything else.
    pub fn go_to_typed(&mut self) -> Result<usize, String> {
        let (line, _) = parse_line(&self.go_to, self.lines.len())?;
        self.go_to_line(line);
        Ok(line)
    }

    /// Goes to line `number`, from 1, as `go_to_typed` does.
    pub fn go_to_line(&mut self, number: usize) {
        let at = number.clamp(1, self.lines.len().max(1)) - 1;
        self.reveal(at);
        self.marked = Some(at);
        self.scroll_to = Some(at);
    }
}

/// Each line's bytes in `text`, without its line ending (`\n` or `\r\n`). A text ending in a line
/// ending has no empty line after it, as an editor numbers it.
pub fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            let end = if at > start && text.as_bytes()[at - 1] == b'\r' { at - 1 } else { at };
            lines.push(start..end);
            start = at + 1;
        }
    }
    if start < text.len() || lines.is_empty() {
        lines.push(start..text.len());
    }
    lines
}

/// Reads `42` or `42:7`, a line from 1 and a column, as a line in a file of `count` lines.
pub fn parse_line(typed: &str, count: usize) -> Result<(usize, Option<usize>), String> {
    let typed = typed.trim();
    let (line, column) = match typed.split_once(':') {
        Some((line, column)) => (line, Some(column)),
        None => (typed, None),
    };
    let Ok(line) = line.trim().parse::<usize>() else {
        return Err(format!("Type a line number from 1 to {count}, such as 42 or 42:7"));
    };
    if line == 0 || line > count {
        return Err(format!("The file has lines 1 to {count}"));
    }
    let column = match column {
        Some(column) => Some(column.trim().parse::<usize>().map_err(|_| "After the colon comes a column, such as 42:7".to_string())?),
        None => None,
    };
    Ok((line, column))
}

/// Splits the highlighter's sections, byte ranges of `text` in order, at the line endings: for
/// each line of `line_ranges(text)`, the parts of sections on it, each as its range within the
/// line and the index of its section.
pub fn sections_by_line(text: &str, sections: &[Range<usize>]) -> Vec<Vec<(Range<usize>, usize)>> {
    let lines = line_ranges(text);
    let mut by_line: Vec<Vec<(Range<usize>, usize)>> = vec![Vec::new(); lines.len()];
    for (index, section) in sections.iter().enumerate() {
        let first = lines.partition_point(|line| line.end < section.start);
        for (at, line) in lines.iter().enumerate().skip(first) {
            if line.start >= section.end {
                break;
            }
            let start = section.start.max(line.start);
            let end = section.end.min(line.end);
            if start < end {
                by_line[at].push((start - line.start..end - line.start, index));
            }
        }
    }
    by_line
}

/// The open code windows, in the order opened, and the one asked to come forward.
#[derive(Debug, Default)]
pub struct CodeWindows {
    windows: Vec<CodeWindow>,
    raise: Option<CodeKey>,
    opened: u64,
}

impl CodeWindows {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn is_open(&self, key: &CodeKey) -> bool {
        self.windows.iter().any(|window| &window.key == key)
    }

    /// Opens `key`'s window with what reading it gave, or brings it forward if it is open.
    pub fn open(&mut self, key: CodeKey, read: impl FnOnce() -> Result<String, String>) -> &mut CodeWindow {
        let at = match self.windows.iter().position(|window| window.key == key) {
            Some(at) => at,
            None => {
                self.opened += 1;
                self.windows.push(CodeWindow::new(key.clone(), self.opened, read()));
                self.windows.len() - 1
            }
        };
        self.raise = Some(key);
        &mut self.windows[at]
    }

    pub fn close(&mut self, key: &CodeKey) {
        self.windows.retain(|window| &window.key != key);
    }

    /// Closes every window but those `keep` keeps, such as when another model opens and the old
    /// one's own code goes.
    pub fn retain(&mut self, keep: impl Fn(&CodeKey) -> bool) {
        self.windows.retain(|window| keep(&window.key));
    }

    pub fn get(&self, key: &CodeKey) -> Option<&CodeWindow> {
        self.windows.iter().find(|window| &window.key == key)
    }

    /// The window numbered `id`.
    pub fn by_id(&self, id: u64) -> Option<&CodeWindow> {
        self.windows.iter().find(|window| window.id == id)
    }

    pub fn get_mut(&mut self, key: &CodeKey) -> Option<&mut CodeWindow> {
        self.windows.iter_mut().find(|window| &window.key == key)
    }

    pub fn iter(&self) -> impl Iterator<Item = &CodeWindow> {
        self.windows.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut CodeWindow> {
        self.windows.iter_mut()
    }

    pub fn keys(&self) -> Vec<CodeKey> {
        self.windows.iter().map(|window| window.key.clone()).collect()
    }

    /// The window asked to come forward since last asked, once.
    pub fn take_raise(&mut self) -> Option<CodeKey> {
        self.raise.take()
    }
}

/// The program and arguments that open `file` at `line` in the user's editor: `command`, the
/// user's own from Settings such as `code -g {file}:{line}`, with `{file}` and `{line}` put in and
/// the file added at the end when it names no `{file}`; without one, the program the operating
/// system opens the file with. Words in `command` split at spaces, and double quotes keep a word
/// with spaces together.
pub fn editor_command(command: Option<&str>, file: &Path, line: usize) -> Result<(String, Vec<String>), String> {
    let path = file.display().to_string();
    let Some(command) = command.map(str::trim).filter(|command| !command.is_empty()) else {
        return Ok(system_opener(path));
    };
    let words = split_words(command)?;
    let names_file = words.iter().any(|word| word.contains("{file}"));
    let mut words: Vec<String> = words.into_iter().map(|word| word.replace("{file}", &path).replace("{line}", &line.to_string())).collect();
    if !names_file {
        words.push(path);
    }
    let program = words.remove(0);
    Ok((program, words))
}

/// How the operating system opens a file, or a folder, with the program it has for it.
pub fn system_opener(path: String) -> (String, Vec<String>) {
    let path = plain_path(&path);
    if cfg!(target_os = "windows") {
        // `start`'s first quoted word is a title, so an empty one comes before the file.
        ("cmd".to_string(), vec!["/C".to_string(), "start".to_string(), String::new(), path])
    } else if cfg!(target_os = "macos") {
        ("open".to_string(), vec![path])
    } else {
        ("xdg-open".to_string(), vec![path])
    }
}

/// A path as people write it: Windows' `start` knows none in the form it gives a folder looked up.
pub fn plain_path(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(shared) => format!(r"\\{shared}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_string(),
    }
}

/// Splits a command into words at spaces, keeping what double quotes hold together.
fn split_words(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut any = false;
    for letter in command.chars() {
        match letter {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' | '\t' if !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            _ => {
                word.push(letter);
                any = true;
            }
        }
    }
    if quoted {
        return Err("The editor command has a quote that isn't closed".to_string());
    }
    if any {
        words.push(word);
    }
    if words.is_empty() {
        return Err("The editor command is empty".to_string());
    }
    Ok(words)
}

/// The editor command kept in `window.json` under `editor`, if the user gave one.
pub fn read_editor(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let whole: serde_json::Value = serde_json::from_str(&text).ok()?;
    whole["editor"].as_str().map(str::trim).filter(|command| !command.is_empty()).map(str::to_string)
}

/// Keeps the editor command in `window.json`, leaving everything else in it as it is; none takes
/// it out, so the operating system's program opens files again.
pub fn write_editor(file: &Path, command: Option<&str>) -> std::io::Result<()> {
    let mut whole: serde_json::Value = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| serde_json::json!({}));
    if !whole.is_object() {
        whole = serde_json::json!({});
    }
    let object = whole.as_object_mut().expect("made an object above");
    match command.map(str::trim).filter(|command| !command.is_empty()) {
        Some(command) => {
            object.insert("editor".to_string(), serde_json::Value::String(command.to_string()));
        }
        None => {
            object.remove("editor");
        }
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, serde_json::to_string_pretty(&whole).unwrap_or_default())
}

/// A source file the code listing names: a module and its files, as `get_code` gives them.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub module: String,
    pub own: bool,
    pub version: Option<u32>,
    pub sources: Vec<String>,
    pub more_sources: bool,
    /// Why crabsim can't run it, such as not built yet.
    pub problem: Option<String>,
}

impl Listed {
    /// The modules in `get_code`'s answer.
    pub fn from_answer(answer: &serde_json::Value) -> Vec<Listed> {
        answer["modules"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|module| Listed {
                module: module["module"].as_str().unwrap_or_default().to_string(),
                own: module["own"].as_bool().unwrap_or(false),
                version: module["version"].as_u64().map(|version| version as u32),
                sources: module["sources"].as_array().into_iter().flatten().filter_map(|source| source.as_str()).map(str::to_string).collect(),
                more_sources: module["more_sources"].as_bool().unwrap_or(false),
                problem: module["problem"].as_str().map(str::to_string),
            })
            .collect()
    }

    pub fn key(&self, file: &str) -> CodeKey {
        CodeKey { module: self.module.clone(), own: self.own, version: self.version, file: file.to_string() }
    }

    /// The source files worth opening first: `.rs` files before the rest, `src/lib.rs` first.
    pub fn files(&self) -> Vec<&str> {
        let mut files: Vec<&str> = self.sources.iter().map(String::as_str).filter(|file| !file.ends_with(".wasm")).collect();
        files.sort_by_key(|file| (*file != "src/lib.rs", Language::of(file) != Language::Rust, file.to_string()));
        files
    }
}

/// Where a source file is on disk: the models folder `root` joined with its path, given the open
/// model for its own code.
pub fn path_on_disk(root: &Path, key: &CodeKey, model: Option<&str>) -> Option<PathBuf> {
    // A library version is copied to `libraries/<name>/v<N>/`, its code in a folder of its name;
    // phase 4's code libraries stay in `code/lib/` until they are read in.
    if let Some(version) = key.version {
        let folder = crabsim_model::LibraryPlaces::version_folder(&root.join(crabsim_model::LIBRARIES_FOLDER), &key.module, version);
        if folder.join(crabsim_model::LIBRARY_FILE).is_file() {
            return Some(folder.join(&key.module).join(&key.file));
        }
    }
    key.relative_path(model).map(|relative| root.join(relative))
}

/// How bright a colour looks, from 0 (black) to 1 (white): the relative luminance of WCAG 2.
pub fn luminance([r, g, b]: [u8; 3]) -> f32 {
    let linear = |channel: u8| {
        let c = channel as f32 / 255.0;
        if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// The contrast ratio of two colours, from 1 (the same) to 21 (black on white).
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The contrast a highlighted token keeps against the code's background: WCAG's AAA (7:1) on the
/// light theme, whose highlighter colours read too pale (Marcus, 2026-12-21), and AA (4.5:1) on
/// the dark one, so comments there stay dimmer than code.
pub fn code_contrast(dark: bool) -> f32 {
    if dark { 4.5 } else { 7.0 }
}

/// `color`, darkened on a light background or lightened on a dark one just enough to stand
/// `ratio` against `background`, keeping its hue; unchanged when it stands already. The
/// highlighters' light themes draw some tokens too pale to read on the window's white.
pub fn readable(color: [u8; 3], background: [u8; 3], ratio: f32) -> [u8; 3] {
    if contrast(color, background) >= ratio {
        return color;
    }
    let toward = if luminance(background) > 0.18 { 0.0 } else { 255.0 };
    let mix = |t: f32| color.map(|channel| (channel as f32 + (toward - channel as f32) * t).round() as u8);
    (1..=20).map(|step| mix(step as f32 / 20.0)).find(|mixed| contrast(*mixed, background) >= ratio).unwrap_or_else(|| mix(1.0))
}
