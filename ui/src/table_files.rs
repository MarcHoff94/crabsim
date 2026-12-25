//! CSV files read into a table and written of one (ADR 0044), each only when the user asks for it:
//! which file, what stands in the way, and what the window says after it. crabsim never reads or
//! writes one on its own, and the table's `csv_file` is only where the two begin. Plain Rust with no
//! egui types.

use crate::tables::{count_words, made_of, Names, Opened, Rows, TableChange};
use crate::workspace::{Refusal, Workspace};
use crabsim_model::Type;
use std::io::{BufRead, ErrorKind};
use std::path::Path;

/// How many of a file's problems are named one by one.
const PROBLEMS_NAMED: usize = 5;

/// What parts a file's cells, as the window offers it.
pub const SEPARATORS: [(char, &str, &str); 2] = [
    (',', "Commas", "times.csv as crabsim and most programs write it"),
    (';', "Semicolons", "With decimal commas, as a German Excel opens it"),
];

/// What the user is asked about a file: which one, and how it is written.
#[derive(Debug, Clone, PartialEq)]
pub struct CsvForm {
    pub table: String,
    pub writes: bool,
    pub file: String,
    /// The CSV files at the top of the models folder.
    pub offered: Vec<String>,
    pub separator: char,
    /// Whether there is a file of this name.
    there: bool,
    looked_at: String,
    pub refused: Option<String>,
}

/// What reading a file came to.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadIn {
    pub change: TableChange,
    pub said: String,
}

impl CsvForm {
    /// Begins from the file the table remembers, or one named after it.
    pub fn new(workspace: &Workspace, table: &str, opened: &Opened, writes: bool) -> CsvForm {
        let offered = workspace.csv_files();
        let named = format!("{table}.csv").replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], " ");
        let file = match &opened.file {
            Some(file) => file.clone(),
            None if writes || offered.contains(&named) => named,
            None => offered.first().cloned().unwrap_or_default(),
        };
        let mut form = CsvForm { table: table.to_string(), writes, file, offered, separator: ',', there: false, looked_at: String::new(), refused: None };
        form.look(workspace);
        form
    }

    /// Looks for the file once it is another: whether it is there, and what parts its cells.
    pub fn look(&mut self, workspace: &Workspace) {
        if self.looked_at == self.file {
            return;
        }
        self.looked_at.clone_from(&self.file);
        let path = workspace.library_file(&with_ending(&self.file)).filter(|path| path.is_file());
        self.there = path.is_some();
        self.refused = None;
        if let Some(separator) = path.filter(|_| self.writes).and_then(|path| separator_of(&path)) {
            self.separator = separator;
        }
    }

    pub fn is_there(&self) -> bool {
        self.there
    }

    pub fn is_ready(&self) -> bool {
        !self.file.trim().is_empty()
    }
}

/// The file `typed` names: a CSV file's name ends in `.csv`.
fn with_ending(typed: &str) -> String {
    let typed = typed.trim();
    if typed.is_empty() || typed.to_lowercase().ends_with(".csv") { typed.to_string() } else { format!("{typed}.csv") }
}

/// What parts the cells of a file already there, by its first line.
fn separator_of(path: &Path) -> Option<char> {
    let mut line = Vec::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?).read_until(b'\n', &mut line).ok()?;
    let separator = crabsim_model::csv_separator(&String::from_utf8_lossy(&line));
    SEPARATORS.iter().any(|(offered, ..)| *offered == separator).then_some(separator)
}

/// Why no CSV file can hold a table of these columns, if so.
pub fn no_csv(opened: &Opened) -> Option<&'static str> {
    opened.columns.columns.iter().any(|column| matches!(column.kind, Type::Table | Type::List(_))).then_some("A CSV file can't hold the tables or lists in its cells")
}

/// Why a file couldn't be read or written, in the user's words.
fn trouble(error: &std::io::Error, file: &str) -> String {
    // What Windows says of a file another program has open.
    let open_elsewhere = cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33));
    match error.kind() {
        _ if open_elsewhere => format!("{file} is open in another program, such as Excel: close it there first"),
        ErrorKind::NotFound => format!("There is no {file}. A file outside the models folder needs its full path"),
        _ => format!("{file}: {error}"),
    }
}

impl Workspace {
    /// The CSV files at the top of the models folder, which the window offers.
    pub fn csv_files(&self) -> Vec<String> {
        self.files_ending(".csv")
    }

    /// Reads a CSV file into rows for `table`, by its columns' headings, or into columns and rows
    /// where it has none yet. Changes nothing itself.
    pub fn read_csv(&self, table: &str, file: &str) -> Result<ReadIn, String> {
        let file = with_ending(file);
        let opened = Opened::read(self.latest(), table)?;
        let path = self.library_file(&file).ok_or("no models folder is open")?;
        let contents = std::fs::read(path).map_err(|error| trouble(&error, &file))?;
        let (columns, rows, said) = if opened.columns.columns.is_empty() {
            let cells = crabsim_model::cells_of_csv(&contents).map_err(|why| listed(&file, &[why]))?;
            let made = made_of(&cells, &Names::new(self.latest())).map_err(|why| format!("{file}: {why}"))?;
            (Some(made.columns), made.rows, made.said)
        } else {
            let rows = crabsim_model::rows_of_csv(&contents, &opened.columns).map_err(|problems| listed(&file, &problems))?;
            let said = format!("Read {} from {file}", count_words(rows.len(), opened.is_list()));
            (None, rows, said)
        };
        Ok(ReadIn { change: TableChange::Read { table: table.to_string(), columns, rows, file }, said })
    }

    /// Writes a table's rows to a CSV file, those of a run where `rows` has them. One that is there
    /// is replaced only where the user was asked. Gives the file as it is called and what to say.
    pub fn write_csv(&self, table: &str, form: &CsvForm, rows: Option<&Rows>) -> Result<(String, String), String> {
        let file = with_ending(&form.file);
        let opened = Opened::read(self.latest(), table)?;
        let path = self.library_file(&file).ok_or("no models folder is open")?;
        if path.is_file() && !form.there {
            return Err(format!("There is a {file} by now: look at it first"));
        }
        let rows = rows.unwrap_or(&opened.rows);
        let text = crabsim_model::csv_of_rows(rows, &opened.columns, form.separator)?;
        std::fs::write(path, text).map_err(|error| trouble(&error, &file))?;
        let said = format!("Wrote {} to {file}", count_words(rows.len(), opened.is_list()));
        Ok((file, said))
    }

    /// Has a table remember the file it was written to, where it can. One step of undo.
    pub fn remember_csv(&mut self, table: &str, file: &str) -> Result<(), Refusal> {
        self.change_table(&TableChange::File { table: table.to_string(), file: file.to_string() }, false).map(|_| ())
    }
}

/// A file's problems, each written to stand after its name.
fn listed(file: &str, problems: &[String]) -> String {
    let after = |problem: &String| format!("{file}{}{problem}", if problem.starts_with([' ', ',', ':']) { "" } else { " " });
    let mut lines: Vec<String> = problems.iter().take(PROBLEMS_NAMED).map(after).collect();
    if problems.len() > PROBLEMS_NAMED {
        lines.push(format!("and {} more", problems.len() - PROBLEMS_NAMED));
    }
    lines.join("\n")
}
