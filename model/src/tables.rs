//! Tables and lists in a model file (ADR 0044, spec issue 403): a `Table`'s columns and rows and a
//! `List`'s values, of an object or of an attribute of the user's own, what can be wrong with them,
//! rows kept in a CSV file, and building them into the engine's tables.
//!
//! ```json
//! { "name": "Cycle times", "class": "Table", "attributes": {
//!     "columns": [{ "name": "Part", "type": "Class<MU>" }, { "object": "Weld 1", "type": "Time" }],
//!     "rows": [["Frame", "00:00:45"], ["Door", "00:00:30"]] } }
//! ```
//!
//! A cell is a value as an attribute's is, `null` when it is empty. A column of type `Table` gives
//! the columns every table in its cells has, whose rows the cell is. How lines read a cell is in
//! [`crate::lookup`].

use crate::types::with_article;
use crate::{Attributes, Model, OwnValue, Problem};
use crabsim::Type;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The `row_index` of a table whose rows are found by number only.
pub const NO_INDEX: &str = "none";

/// What a column is found by, beside its number.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Heading {
    Name(String),
    /// An instance.
    Object(String),
    /// A class or MU class.
    Class(String),
}

impl Heading {
    /// The heading as a lookup and `row_index` write it.
    pub fn text(&self) -> &str {
        match self {
            Heading::Name(text) | Heading::Object(text) | Heading::Class(text) => text,
        }
    }

    /// The key a file gives it by.
    pub fn key(&self) -> &'static str {
        match self {
            Heading::Name(_) => "name",
            Heading::Object(_) => "object",
            Heading::Class(_) => "class",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    pub heading: Heading,
    pub kind: Type,
    /// For a column of type `Table`, the columns of every table in its cells.
    pub inner: Option<Arc<Columns>>,
}

/// A table's columns, and which one's entries find a row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Columns {
    pub columns: Arc<[TableColumn]>,
    /// The column's heading, or [`NO_INDEX`]. The first column when left out.
    pub row_index: Option<String>,
}

impl Columns {
    /// A list's one column, which has no heading, and no row index.
    pub fn of_list(kind: &Type) -> Columns {
        Columns { columns: [TableColumn { heading: Heading::Name(String::new()), kind: kind.clone(), inner: None }].into(), row_index: Some(NO_INDEX.into()) }
    }

    /// Whether these are a list's: no column of a table can be headed by nothing.
    pub fn is_list(&self) -> bool {
        matches!(&self.columns[..], [column] if column.heading.text().is_empty())
    }

    /// The place of the column whose entries find a row. None without one, and for a heading no
    /// column has, which is a problem of its own.
    pub fn index(&self) -> Option<usize> {
        match &self.row_index {
            None => (!self.columns.is_empty()).then_some(0),
            Some(heading) => self.columns.iter().position(|column| column.heading.text() == heading),
        }
    }

    /// The same columns for everything in a cell of the column at `place`: a table's own, a list's
    /// one.
    pub fn inside(&self, place: usize) -> Option<Columns> {
        columns_of(&self.columns.get(place)?.kind, self.columns[place].inner.as_deref())
    }
}

/// The columns of a table or list of type `kind`, `inner` those a table declares. None for a value
/// that is neither.
pub(crate) fn columns_of(kind: &Type, inner: Option<&Columns>) -> Option<Columns> {
    match kind {
        Type::Table => Some(inner.cloned().unwrap_or_default()),
        Type::List(of) => Some(Columns::of_list(of)),
        _ => None,
    }
}

/// What an attribute of the user's own of type `Table` or `List` declares beside its type.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OwnTable {
    /// A table's columns and row index; a list has none.
    pub columns: Columns,
    /// As [`Attributes::reset_to_default`].
    pub reset_to_default: Option<bool>,
    /// As [`Attributes::row_limit`].
    pub row_limit: Option<u64>,
}

/// How a table's rows or a list's values are given.
#[derive(Debug, Clone, PartialEq)]
pub enum Rows {
    /// In the model file, an [`OwnValue::List`]'s values.
    Here(Arc<[Option<OwnValue>]>),
    /// In a CSV file, its path in the models folder (`{"file": "orders.csv"}`).
    File { file: String, read: Option<Arc<FileRows>> },
}

/// A CSV file's rows, read by a table's columns as the model is loaded.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileRows {
    pub rows: Arc<[Option<OwnValue>]>,
    /// What is wrong with the file, as said after its name: `, line 5: …`.
    pub problems: Vec<String>,
    /// What the file held, none if it couldn't be read. A run keeps it, since the file may change.
    pub contents: Option<Arc<[u8]>>,
    /// Each row's line in the file.
    lines: Vec<usize>,
}

impl Rows {
    /// The rows, none for a file that hasn't been read.
    pub fn cells(&self) -> &Arc<[Option<OwnValue>]> {
        static NONE: std::sync::LazyLock<Arc<[Option<OwnValue>]>> = std::sync::LazyLock::new(|| [].into());
        match self {
            Rows::Here(cells) => cells,
            Rows::File { read: Some(read), .. } => &read.rows,
            Rows::File { read: None, .. } => &NONE,
        }
    }

    /// Whether they are in a CSV file that couldn't be read well, a problem already.
    pub(crate) fn unread(&self) -> bool {
        matches!(self, Rows::File { read, .. } if read.as_ref().is_none_or(|read| !read.problems.is_empty()))
    }

    /// The CSV file they are in, if they are.
    pub fn file(&self) -> Option<&str> {
        match self {
            Rows::Here(_) => None,
            Rows::File { file, .. } => Some(file),
        }
    }
}

/// The cell a process time's line reads whatever holds, if it does: `otherwise Cycle times[this, #1]`.
pub(crate) fn always_reads(line: &str) -> Option<crate::Lookup> {
    crate::rules::TimeLine::parse(line).ok().filter(|line| line.when.is_empty())?.cell().cloned()
}

impl Attributes {
    /// The table's cell that is the process time for every MU, `{"table": …}` in a file: its lines are
    /// one that reads it whatever holds.
    pub fn process_time_table(&self) -> Option<crate::Lookup> {
        let [line] = &self.process_time_rules.as_deref()? else { return None };
        always_reads(line)
    }

    /// The columns of a Table or List with these resolved attributes.
    pub fn table_columns(&self, built_in: &str) -> Columns {
        match built_in {
            "List" => Columns::of_list(self.value_type.as_ref().unwrap_or(&Type::Float)),
            _ => Columns { columns: self.columns.clone().unwrap_or_default(), row_index: self.row_index.clone() },
        }
    }

    /// Whether a table made from its class differs from what its class holds in its columns or rows.
    fn sets_a_table(&self) -> bool {
        self.columns.is_some() || self.row_index.is_some() || self.rows.is_some() || self.value_type.is_some()
    }
}

// ---------- Writing ----------

pub(crate) fn write_columns(columns: &[TableColumn]) -> Value {
    let column = |column: &TableColumn| {
        let mut fields = json!({ column.heading.key(): column.heading.text(), "type": column.kind.to_string() });
        if let Some(inner) = &column.inner {
            fields["columns"] = write_columns(&inner.columns);
            if let Some(index) = &inner.row_index {
                fields["row_index"] = json!(index);
            }
        }
        fields
    };
    Value::Array(columns.iter().map(column).collect())
}

pub(crate) fn write_rows(rows: &Rows) -> Value {
    match rows {
        Rows::Here(rows) => write_cells(rows),
        Rows::File { file, .. } => json!({ "file": file }),
    }
}

pub(crate) fn write_cells(cells: &[Option<OwnValue>]) -> Value {
    Value::Array(cells.iter().map(|cell| cell.as_ref().map_or(Value::Null, crate::write::own_value)).collect())
}

// ---------- Typing the cells ----------

/// The value read as one of type `kind`, a table's cells by its columns, each that isn't of its type
/// left as it is.
fn typed(value: &OwnValue, kind: &Type, inner: Option<&Columns>) -> OwnValue {
    match (value, kind) {
        (OwnValue::List(values), Type::List(of)) => OwnValue::List(values.iter().map(|value| value.as_ref().map(|value| typed(value, of, None))).collect()),
        (OwnValue::List(rows), Type::Table) => OwnValue::List(typed_rows(rows, inner.unwrap_or(&Columns::default()), false)),
        _ => crate::coerce(value, kind).unwrap_or_else(|| value.clone()),
    }
}

/// Rows with each cell read by its column, or a list's values, which are its rows' only cells.
fn typed_rows(rows: &[Option<OwnValue>], columns: &Columns, list: bool) -> Arc<[Option<OwnValue>]> {
    if list {
        return rows.iter().map(|value| value.as_ref().map(|value| typed(value, &columns.columns[0].kind, None))).collect();
    }
    let row = |row: &Option<OwnValue>| match row {
        Some(OwnValue::List(cells)) => {
            let kinds = columns.columns.iter().map(Some).chain(std::iter::repeat(None));
            let cells = cells.iter().zip(kinds).map(|(cell, column)| match (cell, column) {
                (Some(cell), Some(column)) => Some(typed(cell, &column.kind, column.inner.as_deref())),
                (cell, _) => cell.clone(),
            });
            Some(OwnValue::List(cells.collect()))
        }
        row => row.clone(),
    };
    rows.iter().map(row).collect()
}

/// A CSV file's cell as a value of type `kind`: an empty one is none.
fn from_text(text: &str, kind: &Type, decimal_comma: bool) -> Result<Option<OwnValue>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let number = |text: &str| if decimal_comma && !text.contains('.') { text.replacen(',', ".", 1) } else { text.to_string() };
    let value = match kind {
        Type::Int | Type::Float => number(text).parse().map(OwnValue::Number).map_err(drop)?,
        Type::Bool => OwnValue::Bool(text.to_ascii_lowercase().parse().map_err(drop)?),
        Type::Time | Type::Length | Type::Speed | Type::Angle | Type::Share => OwnValue::Text(number(text)),
        _ => OwnValue::Text(text.to_string()),
    };
    crate::coerce(&value, kind).map(Some).ok_or(())
}

/// The most problems told of one table, so that a column of the wrong type doesn't fill a page.
const MOST_TOLD: usize = 20;

/// What the CSV file `file` holds: in `places`, what a stored run kept of it, else the file in the
/// models folder. Or what is wrong, as said after its name.
fn contents_of(places: Option<&crate::LibraryPlaces>, file: &str) -> Result<Arc<[u8]>, String> {
    if let Some(message) = file_name_problem(file) {
        return Err(format!(": {message}"));
    }
    let Some(places) = places else { return Err(" can't be read without the models folder it is in".into()) };
    if let Some((_, kept)) = places.table_files.iter().find(|(name, _)| name == file) {
        return Ok(kept.clone());
    }
    match std::fs::read(places.models_folder.join(file)) {
        Ok(bytes) => Ok(bytes.into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(" isn't in the models folder".into()),
        Err(error) => Err(format!(" can't be read: {error}")),
    }
}

/// Reads the rows of `columns` from a CSV file's `contents`: a table's first line has its columns'
/// headings, in any order, and a list's values have no heading.
pub fn rows_of_csv(contents: &Arc<[u8]>, columns: &Columns) -> FileRows {
    FileRows { contents: Some(contents.clone()), ..read_csv(contents, columns, columns.is_list()) }
}

fn read_csv(contents: &[u8], columns: &Columns, list: bool) -> FileRows {
    let failed = |problem: String| FileRows { problems: vec![problem], ..FileRows::default() };
    if columns.columns.iter().any(|column| matches!(column.kind, Type::Table | Type::List(_))) {
        return failed(" can't hold a table whose cells are tables or lists: write its rows in the model".into());
    }
    let csv = match crate::csv::read(contents) {
        Ok(csv) => csv,
        Err(message) => return failed(format!(" {message}")),
    };
    let mut problems = Vec::new();
    let mut lines = csv.rows.iter();
    // Each column's place in the file.
    let places: Vec<Option<usize>> = if list {
        vec![Some(0)]
    } else {
        let Some((_, headings)) = lines.next() else {
            return failed(" is empty: its first line has the columns' headings".into());
        };
        let headings: Vec<&str> = headings.iter().map(|heading| heading.trim()).collect();
        for (place, heading) in headings.iter().enumerate().filter(|(_, heading)| !heading.is_empty()) {
            if !columns.columns.iter().any(|column| column.heading.text() == *heading) {
                let guess = crate::suggest::did_you_mean(heading, columns.columns.iter().map(|column| column.heading.text()));
                problems.push(format!(", line 1: the table has no column `{heading}`{guess}"));
            } else if headings[..place].contains(heading) {
                problems.push(format!(", line 1: `{heading}` stands above two columns"));
            }
        }
        let place = |column: &TableColumn| headings.iter().position(|heading| *heading == column.heading.text());
        for column in columns.columns.iter().filter(|column| place(column).is_none()) {
            problems.push(format!(", line 1: no column is headed `{}`, which the table has: the first line has the headings", column.heading.text()));
        }
        columns.columns.iter().map(place).collect()
    };
    // A cell no column has is told of, never left out: `47,5` is two cells where commas part them.
    let headed: Vec<bool> = if list { vec![true] } else { csv.rows[0].1.iter().map(|heading| !heading.trim().is_empty()).collect() };
    let stray = |given: &[String]| given.iter().enumerate().position(|(place, cell)| !cell.trim().is_empty() && !headed.get(place).copied().unwrap_or(false)).map(|place| given[place].trim().to_string());
    let (mut rows, mut its_lines, mut wrong, mut strays) = (Vec::with_capacity(csv.rows.len()), Vec::with_capacity(csv.rows.len()), 0, 0);
    for (line, given) in lines {
        if let Some(cell) = stray(given) {
            strays += 1;
            if strays <= MOST_TOLD {
                let beside = if list { "a list has one value a line" } else { "no heading stands above it" };
                let comma = if csv.decimal_comma { "" } else { ", and a number is written with a decimal point, such as `47.5`" };
                problems.push(format!(", line {line}: `{cell}` belongs to no column: {beside}{comma}"));
            }
        }
        let mut cells = columns.columns.iter().zip(&places).map(|(column, place)| {
            let text = place.and_then(|place| given.get(place)).map_or("", String::as_str);
            from_text(text, &column.kind, csv.decimal_comma).unwrap_or_else(|()| {
                wrong += 1;
                if wrong <= MOST_TOLD {
                    let of = if list { String::new() } else { format!(", column `{}`", column.heading.text()) };
                    problems.push(format!(", line {line}{of}: {}", crate::types::not_a(&column.kind, &json!(text.trim()))));
                }
                None
            })
        });
        rows.push(if list { cells.next().flatten() } else { Some(OwnValue::List(cells.collect())) });
        its_lines.push(*line);
    }
    if wrong > MOST_TOLD {
        problems.push(format!(": {} more cells aren't of their columns' types", wrong - MOST_TOLD));
    }
    if strays > MOST_TOLD {
        problems.push(format!(": {} more lines have cells that belong to no column", strays - MOST_TOLD));
    }
    FileRows { rows: rows.into(), problems, contents: None, lines: its_lines }
}

/// Why a table can't have this CSV file.
fn file_name_problem(file: &str) -> Option<String> {
    let parts_fine = !file.contains('\\') && file.split('/').all(|part| !matches!(part, "" | "." | "..") && part.trim() == part && !part.contains(':'));
    (!parts_fine || !file.to_ascii_lowercase().ends_with(".csv")).then(|| "a table's file is a `.csv` in the models folder, such as `orders.csv` or `data/orders.csv`".into())
}

impl Model {
    /// The columns of each class's and instance's table as its chain of classes gives them, of those
    /// that give a table something: its place among the classes, or with `true` among the instances,
    /// and whether it is a List.
    fn tables_given(&self) -> Vec<(bool, usize, bool, Columns)> {
        let classes = self.classes.iter().enumerate().filter(|(_, class)| class.attributes.sets_a_table()).map(|(index, class)| (false, index, self.resolve_class(&class.name)));
        let instances = self.instances.iter().enumerate().filter(|(_, instance)| instance.attributes.sets_a_table()).map(|(index, _)| (true, index, self.resolve(index)));
        classes
            .chain(instances)
            .filter_map(|(instance, index, resolved)| {
                let resolved = resolved.filter(|resolved| crate::is_table(resolved.built_in))?;
                Some((instance, index, resolved.built_in == "List", resolved.attributes.table_columns(resolved.built_in)))
            })
            .collect()
    }

    fn attributes_mut(&mut self, instance: bool, index: usize) -> &mut Attributes {
        if instance { &mut self.instances[index].attributes } else { &mut self.classes[index].attributes }
    }

    fn attributes_at(&self, instance: bool, index: usize) -> &Attributes {
        if instance { &self.instances[index].attributes } else { &self.classes[index].attributes }
    }

    /// Reads the CSV files its tables have their rows in, each once, from the models folder or what
    /// a stored run kept of them.
    pub(crate) fn read_table_files(&mut self, places: Option<&crate::LibraryPlaces>) {
        let mut known: HashMap<String, Result<Arc<[u8]>, String>> = HashMap::new();
        for (instance, index, _, columns) in self.tables_given() {
            if let Some(Rows::File { file, read }) = &mut self.attributes_mut(instance, index).rows {
                let contents = known.entry(file.clone()).or_insert_with(|| contents_of(places, file));
                *read = Some(Arc::new(match contents {
                    Ok(contents) => rows_of_csv(contents, &columns),
                    Err(problem) => FileRows { problems: vec![problem.clone()], ..FileRows::default() },
                }));
            }
        }
    }

    /// The CSV files the model's tables have their rows in, each once: with the model file they are
    /// what a run depends on.
    pub fn table_files(&self) -> Vec<&str> {
        self.table_contents().into_iter().map(|(file, _)| file).collect()
    }

    /// Those files with what each held as the model was read, none for one that couldn't be read.
    pub fn table_contents(&self) -> Vec<(&str, Option<&Arc<[u8]>>)> {
        let given = self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes));
        let mut files: Vec<(&str, Option<&Arc<[u8]>>)> = given
            .filter_map(|attributes| match attributes.rows.as_ref()? {
                Rows::File { file, read } => Some((file.as_str(), read.as_ref().and_then(|read| read.contents.as_ref()))),
                Rows::Here(_) => None,
            })
            .collect();
        files.sort_by_key(|(file, _)| *file);
        files.dedup_by_key(|(file, _)| *file);
        files
    }

    /// The CSV files that name the instance or class `name` in a heading or a cell, each with a
    /// pointer to the rows given by it: renaming it doesn't reach into them.
    pub fn table_files_naming(&self, name: &str) -> Vec<(String, &str)> {
        let mut naming = Vec::new();
        for (instance, index, list, columns) in self.tables_given() {
            let Some(Rows::File { file, read: Some(read) }) = &self.attributes_at(instance, index).rows else { continue };
            let headed = columns.columns.iter().any(|column| !matches!(column.heading, Heading::Name(_)) && column.heading.text() == name);
            let names = |at: usize, value: &Option<OwnValue>| matches!(columns.columns[at].kind, Type::Object(_) | Type::Class(_)) && matches!(value, Some(OwnValue::Text(text)) if text == name);
            let in_row = |row: &Option<OwnValue>| match row {
                value if list => names(0, value),
                Some(OwnValue::List(cells)) => cells.iter().enumerate().any(|(at, cell)| names(at, cell)),
                _ => false,
            };
            if headed || read.rows.iter().any(in_row) {
                naming.push((format!("/{}/{index}/attributes/rows", if instance { "instances" } else { "classes" }), file.as_str()));
            }
        }
        naming
    }

    /// Writes every table's cells in their columns' one form, `"45s"` of a `Time` as 0:00:45, as
    /// `write_own_values_by_type` does an attribute's value.
    pub(crate) fn write_rows_by_type(&mut self) {
        for (instance, index, list, columns) in self.tables_given() {
            if let Some(Rows::Here(rows)) = &mut self.attributes_mut(instance, index).rows {
                *rows = typed_rows(rows, &columns, list);
            }
        }
        // The attributes of the user's own that are tables, each with its nearest declaration.
        if !self.classes.iter().flat_map(|class| class.attributes.own_attributes.iter().flatten()).any(|attribute| attribute.table.is_some()) {
            return;
        }
        let declared = |model: &Model, class: &str| -> HashMap<String, (Type, Arc<OwnTable>)> {
            let own = model.resolve_class(class).map(|resolved| resolved.own).unwrap_or_default();
            own.into_iter().filter_map(|own| Some((own.name, (own.kind, own.table?)))).collect()
        };
        let rewrite = |values: &mut Vec<(String, OwnValue)>, its: &HashMap<String, (Type, Arc<OwnTable>)>| {
            for (name, value) in values {
                if let Some((kind, table)) = its.get(name) {
                    *value = typed(value, kind, Some(&table.columns));
                }
            }
        };
        let mut known: HashMap<String, HashMap<String, (Type, Arc<OwnTable>)>> = HashMap::new();
        for index in 0..self.classes.len() {
            let its = declared(self, &self.classes[index].name);
            let attributes = &mut self.classes[index].attributes;
            for attribute in attributes.own_attributes.iter_mut().flatten() {
                if let (Some(table), Some(value)) = (&attribute.table, &mut attribute.default) {
                    *value = typed(value, &attribute.kind, Some(&table.columns));
                }
            }
            rewrite(&mut attributes.own_values, &its);
            known.insert(self.classes[index].name.clone(), its);
        }
        for instance in &mut self.instances {
            if let Some(its) = known.get(&instance.class) {
                rewrite(&mut instance.attributes.own_values, its);
            }
        }
    }
}

// ---------- What can be wrong ----------

/// The names of a model's objects and what has been found of cells naming them, so a long column is
/// checked fast.
struct Checked<'m> {
    model: &'m Model,
    objects: HashSet<&'m str>,
    /// Looks only for values not of their type, not for names of nothing, which a wrong type isn't.
    types_only: bool,
}

impl Checked<'_> {
    fn wrong(&self, value: &OwnValue, kind: &Type) -> Option<String> {
        if self.types_only { self.model.own_value_problem(value, kind) } else { self.model.unfit_value(value, kind) }
    }

    /// What is wrong with the cells of these rows, each below them.
    fn rows(&self, rows: &[Option<OwnValue>], columns: &Columns, list: bool, told: &mut Told) {
        if list {
            return self.column(rows.iter().enumerate().map(|(place, value)| (place, None, value.as_ref())), &columns.columns[0], told);
        }
        for (place, row) in rows.iter().enumerate() {
            match row {
                Some(OwnValue::List(cells)) if cells.len() == columns.columns.len() => {}
                Some(OwnValue::List(cells)) => told.push(format!("/{place}"), Some(place), || {
                    let (cells, columns) = (cells.len(), columns.columns.len());
                    format!("this row has {}, and the table {}: a row gives every column its cell, null for an empty one", counted(cells, "cell"), counted(columns, "column"))
                }),
                row => told.push(format!("/{place}"), Some(place), || format!("a row is a list with a cell for each column, such as [\"Frame\", \"45s\"], and not {}", row.as_ref().map_or(Value::Null, crate::write::own_value))),
            }
        }
        let cell = |row: &'_ Option<OwnValue>, at: usize| match row {
            Some(OwnValue::List(cells)) if cells.len() == columns.columns.len() => cells[at].clone(),
            _ => None,
        };
        for (at, column) in columns.columns.iter().enumerate() {
            let cells: Vec<Option<OwnValue>> = rows.iter().map(|row| cell(row, at)).collect();
            self.column(cells.iter().enumerate().map(|(place, value)| (place, Some(at), value.as_ref())), column, told);
            // Two rows found by one entry are a mistake, not a wrong type.
            if columns.index() == Some(at) && !self.types_only {
                let mut first: HashMap<String, usize> = HashMap::with_capacity(cells.len());
                for (place, value) in cells.iter().enumerate().filter_map(|(place, value)| Some((place, value.as_ref()?))) {
                    if let Some(first) = first.insert(entry_key(value), place) {
                        told.push(format!("/{place}/{at}"), Some(place), || {
                            format!("rows {} and {} both have {} in the row index `{}`, whose entries each find one row", first + 1, place + 1, crate::write::own_value(value), column.heading.text())
                        });
                    }
                }
            }
        }
    }

    fn column<'c>(&self, cells: impl Iterator<Item = (usize, Option<usize>, Option<&'c OwnValue>)>, column: &TableColumn, told: &mut Told) {
        // A name is judged once, however often it stands in the column.
        let mut names: HashMap<&str, bool> = HashMap::new();
        for (place, at, value) in cells {
            let Some(value) = value else { continue };
            let pointer = || match at {
                Some(at) => format!("/{place}/{at}"),
                None => format!("/{place}"),
            };
            match (value, &column.kind) {
                (OwnValue::List(rows), Type::Table) => told.inside(pointer(), Some(place), |told| self.rows(rows, column.inner.as_deref().unwrap_or(&Columns::default()), false, told)),
                (OwnValue::List(values), Type::List(of)) => told.inside(pointer(), Some(place), |told| self.rows(values, &Columns::of_list(of), true, told)),
                (OwnValue::Text(name), Type::Object(_) | Type::Class(_) | Type::Enum(_)) => {
                    let there = || column.kind == Type::Object(None) && self.objects.contains(name.as_str());
                    if !*names.entry(name).or_insert_with(|| there() || self.wrong(value, &column.kind).is_none()) {
                        told.push(pointer(), Some(place), || self.wrong(value, &column.kind).unwrap_or_default());
                    }
                }
                (value, kind) if value.fits(kind) => {}
                (value, kind) => {
                    if let Some(message) = self.wrong(value, kind) {
                        told.push(pointer(), Some(place), || message);
                    }
                }
            }
        }
    }
}

fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// Entries of a row index that are the same have one key.
pub(crate) fn entry_key(value: &OwnValue) -> String {
    match value {
        OwnValue::Text(text) => text.clone(),
        OwnValue::Number(number) | OwnValue::Share(number) => (number + 0.0).to_string(),
        value => value.written(),
    }
}

/// The problems found in one table's rows, the first `most` told each.
struct Told {
    found: Vec<(String, Option<usize>, String)>,
    most: usize,
    more: usize,
}

impl Told {
    fn push(&mut self, pointer: String, row: Option<usize>, message: impl FnOnce() -> String) {
        if self.found.len() < self.most {
            self.found.push((pointer, row, message()));
        } else {
            self.more += 1;
        }
    }

    /// What `inside` finds in the cell at `pointer`, of the row `row` of the whole table.
    fn inside(&mut self, pointer: String, row: Option<usize>, inside: impl FnOnce(&mut Told)) {
        let before = self.found.len();
        inside(self);
        for (at, its_row, _) in &mut self.found[before..] {
            *at = format!("{pointer}{at}");
            *its_row = row;
        }
    }
}

impl Model {
    /// What is wrong with `value`, given for a table or list of type `kind`, `table` what it declares:
    /// each with the pointer below it.
    pub(crate) fn table_value_problems(&self, value: &OwnValue, kind: &Type, table: Option<&OwnTable>) -> Vec<(String, String)> {
        let (Some(columns), OwnValue::List(rows)) = (columns_of(kind, table.map(|table| &table.columns)), value) else {
            let write = if matches!(kind, Type::Table) { "write its rows, each a list of its cells, such as [[\"Frame\", \"45s\"]]" } else { "write its values in a list, [...]" };
            return vec![(String::new(), format!("{} is not {}: {write}", crate::write::own_value(value), with_article(kind)))];
        };
        self.rows_problems(rows, &columns)
    }

    /// What is wrong with the types of `value`, given for the table or list `name` of the user's own,
    /// each with the pointer below it: nothing where one of the classes declaring it has columns it
    /// goes with.
    pub(crate) fn wrong_rows_of(&self, name: &str, value: &OwnValue) -> Vec<(String, String)> {
        let declared = self.classes.iter().flat_map(|class| class.attributes.own_attributes.iter().flatten()).filter(|attribute| attribute.name == name);
        let mut first: Option<Vec<(String, String)>> = None;
        for attribute in declared {
            let wrong = match (columns_of(&attribute.kind, attribute.table.as_ref().map(|table| &table.columns)), value) {
                (Some(columns), OwnValue::List(rows)) => self.wrong_cells(rows, &columns),
                _ => return vec![(String::new(), crate::types::not_a(&attribute.kind, &crate::write::own_value(value)))],
            };
            if wrong.is_empty() {
                return wrong;
            }
            first.get_or_insert(wrong);
        }
        first.unwrap_or_default()
    }

    /// What is wrong with rows of these columns, or with a list's values: a row without a cell
    /// for each column, a cell not of its column's type, an object or class the model doesn't have,
    /// an entry twice in the row index. Each with the pointer below the rows, twenty of them told.
    pub fn rows_problems(&self, rows: &[Option<OwnValue>], columns: &Columns) -> Vec<(String, String)> {
        self.told(rows, columns, false).into_iter().map(|(pointer, _, message)| (pointer, message)).collect()
    }

    /// Those of them that are of the wrong type, every one, whatever isn't there yet aside, as
    /// [`Model::wrong_types`] says it of an attribute's value.
    pub fn wrong_cells(&self, rows: &[Option<OwnValue>], columns: &Columns) -> Vec<(String, String)> {
        self.told(rows, columns, true).into_iter().map(|(pointer, _, message)| (pointer, message)).collect()
    }

    fn told(&self, rows: &[Option<OwnValue>], columns: &Columns, types_only: bool) -> Vec<(String, Option<usize>, String)> {
        // All of the wrong type, so those a file had can be told from those a change adds.
        let mut told = Told { found: Vec::new(), most: if types_only { usize::MAX } else { MOST_TOLD }, more: 0 };
        let checked = Checked { model: self, objects: self.instances.iter().map(|instance| instance.name.as_str()).collect(), types_only };
        checked.rows(rows, columns, columns.is_list(), &mut told);
        if told.more > 0 {
            told.found.push((String::new(), None, format!("{} more of its cells are wrong", told.more)));
        }
        told.found
    }

    /// What is wrong with columns and their row index, each with its pointer below what declares them:
    /// two with one heading, a heading or type naming what the model doesn't have, no column headed as
    /// the row index says.
    pub(crate) fn column_problems(&self, columns: &Columns) -> Vec<(String, String)> {
        let mut problems = Vec::new();
        for (place, column) in columns.columns.iter().enumerate() {
            let heading = column.heading.text();
            let at = format!("/columns/{place}");
            let message = match &column.heading {
                Heading::Name(name) => heading_problem(name),
                Heading::Object(name) if self.instances.is_empty() => Some(format!("there is no object `{name}` here: a class's columns can be headed by names and classes")),
                Heading::Object(name) => (!self.instances.iter().any(|instance| &instance.name == name)).then(|| format!("there is no object `{name}`{}", crate::suggest::did_you_mean(name, self.instances.iter().map(|instance| instance.name.as_str())))),
                Heading::Class(name) => self.no_class(name),
            };
            if let Some(message) = message {
                problems.push((format!("{at}/{}", column.heading.key()), message));
            } else if let Some(first) = columns.columns[..place].iter().position(|other| other.heading.text() == heading) {
                problems.push((format!("{at}/{}", column.heading.key()), format!("columns {} and {} are both headed `{heading}`: a lookup finds a column by its heading", first + 1, place + 1)));
            }
            if let Some(message) = self.unknown_type(&column.kind) {
                problems.push((format!("{at}/type"), message));
            }
            if let Some(inner) = &column.inner {
                problems.extend(self.column_problems(inner).into_iter().map(|(below, message)| (format!("{at}{below}"), message)));
            }
        }
        if let Some(index) = columns.row_index.as_deref().filter(|index| *index != NO_INDEX) {
            let headings = || columns.columns.iter().map(|column| column.heading.text());
            match columns.index().map(|at| &columns.columns[at].kind) {
                None => problems.push(("/row_index".into(), format!("the table has no column `{index}`{}: name one by its heading, or \"none\" to find rows by number only", crate::suggest::did_you_mean(index, headings())))),
                Some(kind @ (Type::Table | Type::List(_))) => problems.push(("/row_index".into(), format!("`{index}` holds {} in each cell, which no row is found by", with_article(kind)))),
                Some(_) => {}
            }
        } else if columns.row_index.is_none() && columns.columns.first().is_some_and(|column| matches!(column.kind, Type::Table | Type::List(_))) {
            problems.push(("/columns/0".into(), "rows are found by the first column's entries, and this one's are tables or lists: put another first or name one in `row_index`".into()));
        }
        problems
    }

    /// That the model has no class or MU class `name`, if it hasn't.
    pub(crate) fn no_class(&self, name: &str) -> Option<String> {
        self.chain(name).is_none().then(|| format!("there is no class `{name}`{}", crate::suggest::did_you_mean(name, crate::BUILT_IN_CLASSES.into_iter().chain(self.classes.iter().map(|class| class.name.as_str())))))
    }

    /// Whether what says which columns the table at this place has couldn't be read, there or in a class
    /// above it: a problem already, and its rows can't be held against them.
    fn table_unread(&self, broken: &crate::read::Broken, instance: bool, index: usize) -> bool {
        let of = if instance { &self.instances[index].class } else { &self.classes[index].name };
        let chain = self.chain(of).map(|(chain, _)| chain).unwrap_or_default();
        let place = |class: &crate::Class| self.classes.iter().position(|known| std::ptr::eq(known, class));
        ["columns", "row_index", "value_type"].into_iter().any(|key| (instance && broken.attributes.contains(&(index, key))) || chain.iter().filter_map(|class| place(class)).any(|class| broken.class_attributes.contains(&(class, key))))
    }

    /// Everything wrong with the tables the model's classes and instances are, each where it is given.
    pub(crate) fn table_problems(&self, broken: &crate::read::Broken) -> Vec<Problem> {
        let mut problems = Vec::new();
        let limits = self.classes.iter().enumerate().map(|(index, class)| (false, index, &class.name, &class.attributes)).chain(self.instances.iter().enumerate().map(|(index, instance)| (true, index, &instance.name, &instance.attributes)));
        for (instance, index, name, attributes) in limits {
            let at = format!("/{}/{index}", if instance { "instances" } else { "classes" });
            if let Some(message) = attributes.row_limit.and_then(row_limit_problem) {
                problems.push(Problem { pointer: format!("{at}/attributes/row_limit"), name: Some(name.clone()), message });
            }
            if instance && name.ends_with(']') && self.is_table_class(&self.instances[index].class) {
                problems.push(Problem { pointer: format!("{at}/name"), name: Some(name.clone()), message: "a table's name can't end with `]`: a line reads a cell as `<table>[<column>, <row>]`".into() });
            }
        }
        for (instance, index, list, columns) in self.tables_given() {
            if self.table_unread(broken, instance, index) {
                continue;
            }
            let attributes = self.attributes_at(instance, index);
            let (at, name) = if instance { (format!("/instances/{index}"), &self.instances[index].name) } else { (format!("/classes/{index}"), &self.classes[index].name) };
            let mut problem = |below: String, message: String| problems.push(Problem { pointer: format!("{at}{below}"), name: Some(name.clone()), message });
            if let Some(message) = attributes.value_type.as_ref().and_then(|kind| self.unknown_type(kind)) {
                problem("/attributes/value_type".into(), message);
            }
            let wrong = if list { Vec::new() } else { self.column_problems(&columns) };
            for (below, message) in &wrong {
                // Columns or a row index of its class's that don't go with its own.
                let key = below.split('/').nth(1).unwrap_or_default();
                let given = if key == "row_index" { attributes.row_index.is_some() } else { attributes.columns.is_some() };
                if given {
                    problem(format!("/attributes{below}"), message.clone());
                } else if key == "row_index" && attributes.columns.is_some() {
                    problem("/attributes/columns".into(), format!("its class's `row_index`: {message}"));
                }
            }
            if !wrong.is_empty() {
                continue;
            }
            let resolved = if instance { self.resolve(index) } else { self.resolve_class(name) };
            let Some(rows) = resolved.and_then(|resolved| resolved.attributes.rows) else { continue };
            // What is wrong with its class's rows is said there, unless they are of other columns here.
            let own = attributes.rows.is_some();
            if !own && attributes.columns.is_none() && attributes.value_type.is_none() && attributes.row_index.is_none() {
                continue;
            }
            let place = if own { "/attributes/rows" } else if list { "/attributes/value_type" } else if attributes.columns.is_some() { "/attributes/columns" } else { "/attributes/row_index" };
            if let (Rows::File { file, read }, true) = (&rows, own) {
                match read {
                    None => problem(place.into(), format!("`{file}` hasn't been read: load the model with its models folder")),
                    Some(read) => read.problems.iter().for_each(|message| problem(place.into(), format!("`{file}`{message}"))),
                }
            }
            for (below, row, message) in self.told(rows.cells(), &columns, false) {
                let line = |read: &FileRows| row.and_then(|row| read.lines.get(row).copied());
                match &rows {
                    _ if !own => {
                        problem(place.into(), format!("its class's rows don't go with these columns: {}{message}", row.map_or(String::new(), |row| format!("row {}: ", row + 1))));
                        break;
                    }
                    Rows::File { file, read } => {
                        let line = read.as_deref().and_then(line).map_or(String::new(), |line| format!(", line {line}"));
                        problem(place.into(), format!("`{file}`{line}: {message}"));
                    }
                    Rows::Here(_) => problem(format!("{place}{below}"), message),
                }
            }
        }
        problems
    }
}

/// Why a table can't have this row limit.
pub(crate) fn row_limit_problem(limit: u64) -> Option<String> {
    (limit == 0 || limit > u64::from(u32::MAX)).then(|| format!("a table's row limit is from 1 to {}", u32::MAX))
}

/// Why a column can't be headed by the name `name`: a lookup would read it as something else.
fn heading_problem(name: &str) -> Option<String> {
    if name.is_empty() || name.trim() != name {
        Some("a column's name can't be empty or start or end with spaces".into())
    } else if name.contains([',', '[', ']']) || name.starts_with('#') {
        Some(format!("a column can't be named `{name}`: a lookup writes `[<column>, <row>]` and a place by number with `#`, so leave out commas, brackets and a `#` in front"))
    } else if matches!(name, "this" | "mu.class" | NO_INDEX) {
        Some(format!("a column can't be named `{name}`, which means something else in a lookup or as a row index"))
    } else {
        None
    }
}

// ---------- Found by name ----------

/// A table or list found by its name ([`Model::open_table`]), to read its rows and change them where
/// a file gives them. Its columns are found by heading and its rows by entry, or either by place,
/// `#2` being the second, as a lookup writes them.
#[derive(Debug, Clone)]
pub struct OpenTable {
    /// Whether it is an instance's or a class's.
    pub instance: bool,
    /// That instance or class.
    pub owner: String,
    /// What gives its rows among the owner's `attributes`: `rows`, or the attribute of the user's own
    /// that it is.
    pub attribute: String,
    /// For a table in a cell, the cells it lies in from the outermost table's, each its row and
    /// column counted from 0, no column in a list, whose rows are its values.
    pub within: Vec<(usize, Option<usize>)>,
    pub columns: Columns,
    pub rows: Arc<[Option<OwnValue>]>,
    /// The outermost table's rows, its own when it lies in no cell.
    pub whole: Arc<[Option<OwnValue>]>,
    /// The CSV file the outermost table's rows lie in.
    pub file: Option<String>,
    /// Where the outermost table's rows come from.
    pub origin: crate::Origin,
    entries: std::cell::OnceCell<HashMap<String, usize>>,
}

impl OpenTable {
    pub fn is_list(&self) -> bool {
        self.columns.is_list()
    }

    /// The place `#2` names among `count`, `None` for a text that isn't one.
    fn place(text: &str, count: usize, what: &str) -> Option<Result<usize, String>> {
        let number = text.trim().strip_prefix('#')?.trim();
        Some(match number.parse::<usize>() {
            Ok(place @ 1..) if place <= count => Ok(place - 1),
            Ok(1..) => Err(format!("there is no {what} `{}`: it has {count}", text.trim())),
            _ => Err(format!("`{}` is no place, which is counted from 1, such as `#2`", text.trim())),
        })
    }

    /// The column headed `wanted`, or at the place `#2`.
    pub fn column(&self, wanted: &str) -> Result<usize, String> {
        let columns = &self.columns.columns;
        if let Some(place) = OpenTable::place(wanted, columns.len(), "column") {
            return place;
        }
        columns.iter().position(|column| column.heading.text() == wanted.trim()).ok_or_else(|| {
            if columns.is_empty() {
                return format!("there is no column `{wanted}`: it has no columns yet");
            }
            let headings = || columns.iter().map(|column| column.heading.text());
            let listed = headings().take(MOST_TOLD).map(|heading| format!("`{heading}`")).collect::<Vec<_>>().join(", ");
            let more = if columns.len() > MOST_TOLD { ", …" } else { "" };
            format!("there is no column `{wanted}`{}: it has {listed}{more}", crate::suggest::did_you_mean(wanted, headings()))
        })
    }

    /// The row whose entry in the row index is `wanted`, or the one at the place `#2`.
    pub fn row(&self, wanted: &Value) -> Result<usize, String> {
        let written = wanted.as_str().map_or_else(|| wanted.to_string(), |text| text.trim().to_string());
        if let Some(place) = wanted.as_str().and_then(|text| OpenTable::place(text, self.rows.len(), "row")) {
            return place;
        }
        let Some(index) = self.columns.index().filter(|_| !self.is_list()) else {
            let what = if self.is_list() { "a list's values" } else { "the rows of a table without a row index" };
            return Err(format!("`{written}` finds no row: {what} are found by place, such as `#2`"));
        };
        let column = &self.columns.columns[index];
        // A number may come as text, and an entry that is a text as a number.
        let as_text = crate::coerce(&OwnValue::Text(written.clone()), &column.kind);
        let as_json = || crate::coerce(&crate::types::own_value(&serde_json::from_str(&written).ok()?)?, &column.kind);
        let entry = |row: &Option<OwnValue>| match row {
            Some(OwnValue::List(cells)) => cells.get(index)?.as_ref().map(entry_key),
            _ => None,
        };
        let entries = self.entries.get_or_init(|| {
            let mut entries = HashMap::with_capacity(self.rows.len());
            for (place, key) in self.rows.iter().enumerate().filter_map(|(place, row)| Some((place, entry(row)?))) {
                entries.entry(key).or_insert(place);
            }
            entries
        });
        if let Some(found) = as_text.or_else(as_json).and_then(|entry| entries.get(&entry_key(&entry))) {
            return Ok(*found);
        }
        // In the rows' order, so that of two as close the first is always the one named.
        let written_in_order: Vec<String> = self.rows.iter().filter_map(entry).collect();
        let place = written.parse::<usize>().ok().filter(|place| (1..=self.rows.len()).contains(place)).map(|place| format!(", and the row at place {place} is `#{place}`")).unwrap_or_default();
        Err(format!("no row has `{written}` in the row index `{}`{}{place}", column.heading.text(), crate::suggest::did_you_mean(&written, written_in_order.iter().map(String::as_str))))
    }

    /// The value of a cell, none for an empty one.
    pub fn cell(&self, row: usize, column: usize) -> Option<&OwnValue> {
        match self.rows.get(row)? {
            value if self.is_list() => value.as_ref(),
            Some(OwnValue::List(cells)) => cells.get(column)?.as_ref(),
            _ => None,
        }
    }

    /// The table or list in a cell, empty where the cell is.
    fn inside(self, row: usize, column: usize) -> Result<OpenTable, String> {
        let Some(columns) = self.columns.inside(column) else {
            return Err(format!("its cells there are of type {}, not tables or lists", self.columns.columns[column].kind));
        };
        let rows = match self.cell(row, column) {
            Some(OwnValue::List(rows)) => rows.clone(),
            _ => [].into(),
        };
        let at = (row, (!self.is_list()).then_some(column));
        let within = self.within.into_iter().chain([at]).collect();
        Ok(OpenTable { within, columns, rows, entries: Default::default(), ..self })
    }
}

/// A table's rows or a list's values as a model file writes them.
pub fn rows_json(rows: &[Option<OwnValue>]) -> Value {
    write_cells(rows)
}

impl Model {
    /// The table or list called `name`: an instance or a class of tables, one in an attribute of the
    /// user's own as `<instance or class>.<attribute>`, or one in a cell of these as a lookup writes it,
    /// `Plans[Steps, Frame]`. Of a model with problems, what can be read of it.
    pub fn open_table(&self, name: &str) -> Result<OpenTable, String> {
        if let Some(lookup) = crate::Lookup::parse(name) {
            let lookup = lookup?;
            let mut table = self.open_table(&lookup.table)?;
            for cell in &lookup.cells {
                let column = match (&cell.column, table.is_list()) {
                    (Some(column), false) => table.column(&column.text())?,
                    (None, true) => 0,
                    (Some(_), true) => return Err(format!("`{name}`: a list's values are found by place alone, such as `[#2]`")),
                    (None, false) => return Err(format!("`{name}`: a table's cell is found by its column and its row, `[<column>, <row>]`")),
                };
                let row = table.row(&json!(cell.row.text()))?;
                table = table.inside(row, column).map_err(|why| format!("`{name}`: {why}"))?;
            }
            return Ok(table);
        }
        let of_rows = |instance: bool, resolved: crate::Resolved| {
            let origin = resolved.origin(crate::Attribute::Rows).clone();
            let rows = resolved.attributes.rows.as_ref();
            let (cells, file) = (rows.map_or_else(|| [].into(), |rows| rows.cells().clone()), rows.and_then(Rows::file).map(str::to_string));
            OpenTable { instance, owner: name.to_string(), attribute: "rows".into(), within: Vec::new(), columns: resolved.attributes.table_columns(resolved.built_in), whole: cells.clone(), rows: cells, file, origin, entries: Default::default() }
        };
        let place = |name: &str| self.instances.iter().position(|instance| instance.name == name);
        let object = place(name).and_then(|index| self.resolve(index));
        let class = self.resolve_class(name);
        let other = object.as_ref().or(class.as_ref()).map(|resolved| resolved.built_in);
        if let Some(resolved) = object.filter(|resolved| crate::is_table(resolved.built_in)) {
            return Ok(of_rows(true, resolved));
        }
        if let Some(resolved) = class.filter(|resolved| crate::is_table(resolved.built_in)) {
            return Ok(of_rows(false, resolved));
        }
        // A name may hold dots itself, so each is tried.
        let mut of_other_type = None;
        for (at, _) in name.match_indices('.') {
            let (owner, attribute) = (&name[..at], &name[at + 1..]);
            for instance in [true, false] {
                let resolved = if instance { place(owner).and_then(|index| self.resolve(index)) } else { self.resolve_class(owner) };
                let Some(own) = resolved.and_then(|resolved| resolved.own(attribute).cloned()) else { continue };
                let (Some(columns), OwnValue::List(rows)) = (columns_of(&own.kind, own.table.as_ref().map(|table| &table.columns)), &own.value) else {
                    of_other_type.get_or_insert(own.kind);
                    continue;
                };
                return Ok(OpenTable { instance, owner: owner.to_string(), attribute: attribute.to_string(), within: Vec::new(), columns, rows: rows.clone(), whole: rows.clone(), file: None, origin: own.origin, entries: Default::default() });
            }
        }
        Err(match (other, of_other_type) {
            (Some(built_in), _) => format!("`{name}` is of class {built_in}, not a table or a list"),
            (None, Some(kind)) => format!("`{name}` is of type {kind}, not a table or a list"),
            (None, None) => {
                let objects = self.instances.iter().filter(|instance| self.is_table_class(&instance.class)).map(|instance| instance.name.clone());
                let classes = self.classes.iter().filter(|class| self.is_table_class(&class.name)).map(|class| class.name.clone());
                // Those in the attributes of the object or class before a dot.
                let owned = name.match_indices('.').flat_map(|(at, _)| {
                    let owner = &name[..at];
                    let resolved = place(owner).and_then(|index| self.resolve(index)).or_else(|| self.resolve_class(owner));
                    let own = resolved.map(|resolved| resolved.own).unwrap_or_default();
                    own.into_iter().filter(|own| matches!(own.kind, Type::Table | Type::List(_))).map(move |own| format!("{owner}.{}", own.name)).collect::<Vec<_>>()
                });
                let tables: Vec<String> = objects.chain(classes).chain(owned).collect();
                format!("there is no table or list `{name}`{}: name one of the model's, one in an attribute as `<object>.<attribute>`, or one in a cell as `<table>[<column>, <row>]`", crate::suggest::did_you_mean(name, tables.iter().map(String::as_str)))
            }
        })
    }
}

// ---------- Building ----------

/// Where a table stands in a model: an object, or an attribute of the user's own of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableSpot {
    Object(usize),
    Own { object: usize, attribute: String },
}

/// Rows built already, with what they were built from, so that no other lies where it did.
struct Known {
    contents: Arc<crabsim::tables::Contents>,
    _from: (Arc<[Option<OwnValue>]>, Arc<[TableColumn]>),
}

/// Builds a model's tables into the engine's.
pub(crate) struct Building<'m> {
    model: &'m Model,
    pub classes: Arc<crabsim::ClassTree>,
    class_ids: HashMap<String, crabsim::ClassId>,
    objects: &'m HashMap<&'m str, u32>,
    texts: HashMap<&'m str, f64>,
    /// Rows without tables in them, by where they lie and their columns, shared by every object that
    /// has its class's.
    known: HashMap<(usize, usize), Known>,
    pub tables: HashMap<TableSpot, crabsim::TableId>,
}

impl<'m> Building<'m> {
    /// Building with `tables`, those of the objects, in the engine's model already.
    pub fn new(model: &'m Model, mu_classes: &[String], objects: &'m HashMap<&'m str, u32>, texts: &'m [String], tables: HashMap<TableSpot, crabsim::TableId>) -> Building<'m> {
        let mut names: Vec<String> = crate::BUILT_IN_CLASSES.map(str::to_string).to_vec();
        names.extend(model.classes.iter().filter(|class| !class.refines_built_in()).map(|class| class.name.clone()));
        let class_ids: HashMap<String, crabsim::ClassId> = names.iter().enumerate().map(|(id, name)| (name.clone(), id as crabsim::ClassId)).collect();
        let id = |name: &str| class_ids.get(name).copied();
        let classes = crabsim::ClassTree {
            parents: names.iter().map(|name| model.class(name).filter(|class| !class.refines_built_in()).and_then(|class| id(&class.parent))).collect(),
            mu_kinds: mu_classes.iter().map(|class| id(class).or_else(|| id(crate::BUILT_IN_MU_CLASS)).expect("a built-in class")).collect(),
            objects: model.instances.iter().map(|instance| id(&instance.class).expect("checked: an instance's class is in the model")).collect(),
            names,
        };
        let texts = texts.iter().enumerate().map(|(id, text)| (text.as_str(), id as f64)).collect();
        Building { model, classes: Arc::new(classes), class_ids, objects, texts, known: HashMap::new(), tables }
    }

    /// Gives every table that is an object its columns and rows, and adds those the attributes of
    /// objects hold.
    pub fn objects(&mut self, description: &mut crabsim::ModelDescription) {
        for index in 0..self.model.instances.len() {
            if let Some(&id) = self.tables.get(&TableSpot::Object(index)) {
                let table = self.object(index, description);
                description.set_table(id, table);
                continue;
            }
            let resolved = self.model.resolve(index).expect("checked: every instance's chain of classes is sound");
            for own in resolved.own.iter().filter(|own| matches!(own.kind, Type::Table | Type::List(_))) {
                self.own(index, own, description);
            }
        }
    }

    /// A value as a cell of the run's, one of a table's rows or a list's values added as a table.
    fn value(&mut self, value: &OwnValue, kind: &Type, inner: Option<&Columns>, name: &str, description: &mut crabsim::ModelDescription) -> f64 {
        match (value, kind) {
            (OwnValue::Text(name), Type::Object(_)) => self.objects.get(name.as_str()).map_or(crabsim::tables::EMPTY, |&id| f64::from(id)),
            (OwnValue::Text(name), Type::Class(_)) => self.class_ids.get(name).map_or(crabsim::tables::EMPTY, |&id| f64::from(id)),
            (OwnValue::Text(text), _) => self.texts.get(text.as_str()).copied().unwrap_or(-1.0),
            (OwnValue::List(rows), kind) => {
                let columns = columns_of(kind, inner).expect("only a table or a list has rows");
                let contents = self.contents(rows, &columns, matches!(kind, Type::List(_)), name, description);
                f64::from(description.add_inner_table(description_of(name, contents)))
            }
            (OwnValue::Bool(value), _) => f64::from(u8::from(*value)),
            (OwnValue::Time(time), _) => time.as_millis() as f64,
            (OwnValue::Number(value) | OwnValue::Share(value), _) => *value,
        }
    }

    fn contents(&mut self, rows: &Arc<[Option<OwnValue>]>, columns: &Columns, list: bool, name: &str, description: &mut crabsim::ModelDescription) -> Arc<crabsim::tables::Contents> {
        let shared = (!list && !columns.columns.iter().any(|column| matches!(column.kind, Type::Table | Type::List(_)))).then(|| (rows.as_ptr() as usize, columns.columns.as_ptr() as usize));
        if let Some(known) = shared.and_then(|key| self.known.get(&key)).filter(|known| known.contents.shape().row_index() == columns.index().map(|at| at as u32)) {
            return known.contents.clone();
        }
        let shape = self.shape(columns);
        let mut cells = Vec::with_capacity(rows.len() * columns.columns.len());
        for (place, row) in rows.iter().enumerate() {
            let one = std::slice::from_ref(row);
            let row = match row {
                _ if list => one,
                Some(OwnValue::List(row)) => &row[..],
                _ => unreachable!("checked: a row is a list of cells"),
            };
            for (cell, column) in row.iter().zip(columns.columns.iter()) {
                let inside = || format!("{name}[{}, #{}]", column.heading.text(), place + 1);
                cells.push(match cell {
                    None => crabsim::tables::EMPTY,
                    Some(value @ OwnValue::List(_)) => self.value(value, &column.kind, column.inner.as_deref(), &inside(), description),
                    Some(value) => match crate::coerce(value, &column.kind) {
                        Some(value) => self.value(&value, &column.kind, None, name, description),
                        None => crabsim::tables::EMPTY,
                    },
                });
            }
        }
        let contents = Arc::new(crabsim::tables::Contents::new(shape, &cells).unwrap_or_else(|problems| panic!("checked: the rows of `{name}` make a table: {problems:?}")));
        if let Some(key) = shared {
            self.known.insert(key, Known { contents: contents.clone(), _from: (rows.clone(), columns.columns.clone()) });
        }
        contents
    }

    fn shape(&self, columns: &Columns) -> Arc<crabsim::tables::Shape> {
        use crabsim::tables::Column;
        let column = |column: &TableColumn| {
            let (text, kind) = (column.heading.text(), column.kind.clone());
            let mut built = match &column.heading {
                Heading::Name(_) => Column::named(text, kind),
                Heading::Object(name) => Column::of_object(self.objects[name.as_str()], text, kind),
                Heading::Class(name) => Column::of_class(self.class_ids[name], text, kind),
            };
            if let Type::Enum(name) = &column.kind {
                built.words = self.model.enum_words(name).unwrap_or_default().iter().filter_map(|word| self.texts.get(word.as_str()).copied()).collect();
            }
            built
        };
        let index = columns.index().map(|at| at as u32);
        crabsim::tables::Shape::new(columns.columns.iter().map(column).collect(), index, self.classes.clone()).unwrap_or_else(|problems| panic!("checked: the columns make a table: {problems:?}"))
    }

    /// The table the instance at `index`, a Table or List, is.
    fn object(&mut self, index: usize, description: &mut crabsim::ModelDescription) -> crabsim::TableDescription {
        let resolved = self.model.resolve(index).expect("checked: every instance's chain of classes is sound");
        let instance = &self.model.instances[index];
        let (columns, list) = (resolved.attributes.table_columns(resolved.built_in), resolved.built_in == "List");
        let rows = resolved.attributes.rows.as_ref().map_or_else(|| [].into(), |rows| rows.cells().clone());
        let class_rows = self.model.resolve_class(&instance.class).and_then(|class| class.attributes.rows).map(|rows| rows.cells().clone());
        let table = OwnTable { columns, reset_to_default: resolved.attributes.reset_to_default, row_limit: resolved.attributes.row_limit };
        self.described(&instance.name, &rows, class_rows, &table, list, description)
    }

    /// Adds the table an attribute of the user's own of the instance at `index` holds.
    fn own(&mut self, index: usize, own: &crate::OwnResolved, description: &mut crabsim::ModelDescription) {
        let instance = &self.model.instances[index];
        let (OwnValue::List(rows), Some(columns)) = (&own.value, columns_of(&own.kind, own.table.as_ref().map(|table| &table.columns))) else {
            unreachable!("checked: a table's value is its rows")
        };
        let class_rows = self.model.resolve_class(&instance.class).and_then(|class| class.own(&own.name).cloned()).filter(|class| class.origin != crate::Origin::BuiltIn).and_then(|class| match class.value {
            OwnValue::List(rows) => Some(rows),
            _ => None,
        });
        let table = OwnTable { columns, ..own.table.as_deref().cloned().unwrap_or_default() };
        let described = self.described(&format!("{}.{}", instance.name, own.name), rows, class_rows, &table, matches!(own.kind, Type::List(_)), description);
        let id = description.add_inner_table(described);
        self.tables.insert(TableSpot::Own { object: index, attribute: own.name.clone() }, id);
    }

    fn described(&mut self, name: &str, rows: &Arc<[Option<OwnValue>]>, class_rows: Option<Arc<[Option<OwnValue>]>>, table: &OwnTable, list: bool, description: &mut crabsim::ModelDescription) -> crabsim::TableDescription {
        let contents = self.contents(rows, &table.columns, list, name, description);
        let class_rows = match class_rows {
            Some(class) if Arc::ptr_eq(&class, rows) => Some(contents.clone()),
            // Its class's rows, where its own columns still take them.
            Some(class) if self.model.rows_problems(&class, &table.columns).is_empty() => Some(self.contents(&class, &table.columns, list, name, description)),
            _ => None,
        };
        crabsim::TableDescription {
            class_rows,
            reset_to_default: table.reset_to_default.unwrap_or(true),
            row_limit: table.row_limit.map_or(crabsim::tables::ROW_LIMIT, |limit| u32::try_from(limit).unwrap_or(u32::MAX)),
            ..description_of(name, contents)
        }
    }
}

/// A table without columns, until what it holds is known.
pub(crate) fn no_rows(name: &str) -> crabsim::TableDescription {
    let shape = crabsim::tables::Shape::new(Vec::new(), None, Arc::default()).expect("no column is wrong");
    crabsim::TableDescription::new(name, crabsim::tables::Contents::new(shape, &[]).expect("no cell is wrong"))
}

fn description_of(name: &str, rows: Arc<crabsim::tables::Contents>) -> crabsim::TableDescription {
    crabsim::TableDescription { name: name.to_string(), rows, class_rows: None, reset_to_default: true, row_limit: crabsim::tables::ROW_LIMIT }
}

impl Model {
    /// Whether the model has a table: an object that is one, or an attribute of the user's own.
    pub fn has_tables(&self) -> bool {
        self.classes.iter().any(|class| class.attributes.own_attributes.iter().flatten().any(|attribute| attribute.table.is_some())) || self.instances.iter().any(|instance| self.is_table_class(&instance.class))
    }

    /// Every text the cells of the model's tables hold: `String`s and enums' words, and the words of
    /// the enums their columns are of.
    pub(crate) fn texts_in_tables(&self) -> Vec<String> {
        let mut texts = Vec::new();
        for (instance, index, list, columns) in self.tables_given() {
            texts_of_rows(self, self.attributes_at(instance, index).rows.as_ref().map_or(&[][..], |rows| rows.cells()), &columns, list, &mut texts);
        }
        let given = || self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes)).flat_map(|attributes| &attributes.own_values);
        for attribute in self.classes.iter().flat_map(|class| class.attributes.own_attributes.iter().flatten()) {
            let Some(columns) = columns_of(&attribute.kind, attribute.table.as_ref().map(|table| &table.columns)) else { continue };
            let list = matches!(attribute.kind, Type::List(_));
            texts_of_rows(self, &[], &columns, list, &mut texts);
            for value in attribute.default.iter().chain(given().filter(|(name, _)| *name == attribute.name).map(|(_, value)| value)) {
                if let OwnValue::List(rows) = value {
                    texts_of_rows(self, rows, &columns, list, &mut texts);
                }
            }
        }
        texts
    }

    /// The resolved columns and rows of the table at `place`, and whether it is a list.
    pub fn table_at(&self, place: &TableSpot) -> Option<(Columns, Arc<[Option<OwnValue>]>, bool)> {
        match place {
            TableSpot::Object(index) => {
                let resolved = self.resolve(*index).filter(|resolved| crate::is_table(resolved.built_in))?;
                let rows = resolved.attributes.rows.as_ref().map_or_else(|| [].into(), |rows| rows.cells().clone());
                Some((resolved.attributes.table_columns(resolved.built_in), rows, resolved.built_in == "List"))
            }
            TableSpot::Own { object, attribute } => {
                let resolved = self.resolve(*object)?;
                let own = resolved.own(attribute)?;
                let columns = columns_of(&own.kind, own.table.as_ref().map(|table| &table.columns))?;
                let OwnValue::List(rows) = &own.value else { return None };
                Some((columns, rows.clone(), matches!(own.kind, Type::List(_))))
            }
        }
    }
}

fn texts_of_rows(model: &Model, rows: &[Option<OwnValue>], columns: &Columns, list: bool, texts: &mut Vec<String>) {
    for (at, column) in columns.columns.iter().enumerate() {
        if let Type::Enum(name) = &column.kind {
            texts.extend(model.enum_words(name).unwrap_or_default());
        }
        let cells = rows.iter().filter_map(|row| match row {
            value if list => value.as_ref(),
            Some(OwnValue::List(cells)) => cells.get(at)?.as_ref(),
            _ => None,
        });
        match &column.kind {
            Type::String | Type::Enum(_) => texts.extend(cells.filter_map(|value| if let OwnValue::Text(text) = value { Some(text.clone()) } else { None })),
            kind @ (Type::Table | Type::List(_)) => {
                let inner = columns_of(kind, column.inner.as_deref()).expect("a table or a list");
                let list = matches!(kind, Type::List(_));
                texts_of_rows(model, &[], &inner, list, texts);
                for value in cells {
                    if let OwnValue::List(rows) = value {
                        texts_of_rows(model, rows, &inner, list, texts);
                    }
                }
            }
            _ => {}
        }
    }
}
