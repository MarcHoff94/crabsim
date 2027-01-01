//! Reading and changing the rows of tables and lists (ADR 0044, spec issue 403's T11): `get_rows`
//! gives a page of them, and `set_cells`, `add_rows`, `remove_rows` and `sort_rows` change them in a model file,
//! each a change operation as every other (`crate::edits`), so an agent works on a table of thousands
//! of rows without reading or writing them all. A row is found by its entry in the row index or by
//! place, `#2`, a column by its heading or place, all as the table stood before the call. `get_rows`
//! finds rows by a condition (`where`) and `sort_rows` orders them by the engine's own search, as code
//! does a run's (ADR 0047, `crabsim_model`'s `find.rs`).
//!
//! A table's rows are always in the model. `add_rows` reads a CSV file into it and `write_rows` writes
//! one from it, each only when called; the table's `csv_file` says which one it was last read from.

use crate::drafts::Given;
use crate::edit::{Change, ComesFrom};
use crate::edits::{perform, Asked, Asks, ChangeOutput};
use crate::graph::model_text;
use crate::{Catalogue, Effect, Operation, OperationError};
use crabsim_model::{rows_json, Model, OpenTable, Origin, OwnValue, Type};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// The rows `get_rows` gives when not told, the most it gives, and the most cells.
const ROWS: usize = 50;
const ROWS_MOST: usize = 1_000;
const CELLS_MOST: usize = 5_000;
/// A table in a cell with more rows than this is only counted.
const NESTED_MOST: usize = 5;
/// The longest rows get_attributes and query_model give whole, as JSON text.
const FOLDED_FROM: usize = 2_000;

/// How many rows `value`, a table's rows or a list's values as a model file writes them, has, if they
/// are too long to give whole.
pub(crate) fn folded(value: &Value) -> Option<usize> {
    let rows = value.as_array()?;
    (rows.len() > FOLDED_FROM / 2 || value.to_string().len() > FOLDED_FROM).then_some(rows.len())
}

/// The same of rows not written yet, where their number alone says so: writing 100,000 takes longer
/// than all else a front-end asks of a table.
pub(crate) fn folded_unwritten(rows: &[Option<crabsim_model::OwnValue>]) -> Option<usize> {
    (rows.len() > FOLDED_FROM / 2).then_some(rows.len())
}

// --- get_rows ---

pub struct GetRows;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetRowsInput {
    /// A model file, or else `run`.
    pub path: Option<String>,
    /// A run, such as `run-3`, for the rows it began with.
    pub run: Option<String>,
    /// A Table or List, or a class of them, by its name; `<object>.<attribute>` for an attribute of the
    /// user's own; `Plans[Steps, Frame]` for a table in the cell of column `Steps` and row `Frame`.
    pub table: String,
    /// The first row to give, from 1.
    pub from: Option<usize>,
    /// 50 if left out, at most 1,000.
    pub limit: Option<usize>,
    /// Instead, only these rows, each by its entry in the row index or its place, `"#2"`.
    pub rows: Option<Vec<Value>>,
    /// Only the rows that match, such as `Status = open and Due < 8:00:00`: `syntax` of kind `table`
    /// gives its form.
    #[serde(rename = "where")]
    pub condition: Option<String>,
}

/// A column of a table.
#[derive(Serialize, JsonSchema)]
pub struct ColumnOutput {
    pub heading: String,
    /// What heads it: a `name`, an `object` or a `class`.
    pub headed_by: &'static str,
    #[serde(rename = "type")]
    pub value_type: String,
}

#[derive(Serialize, JsonSchema)]
pub struct GetRowsOutput {
    pub table: String,
    /// None for a list, whose rows are its values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<ColumnOutput>,
    /// The type of a list's values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
    /// The column whose entries find a row: left out where rows are found by place only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_index: Option<String>,
    /// How many rows it has.
    pub count: usize,
    /// How many of them match `where`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matching: Option<usize>,
    /// Each a list of its cells by column, null for an empty one, or a list's value. A longer table in
    /// a cell is `{"count": n}`: name that cell as the `table` to read it.
    pub rows: Vec<Value>,
    /// The places of the rows asked for by `rows` or `where`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<usize>,
    /// The `from` of the next rows, if there are more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<usize>,
    /// The CSV file its rows were last read from or written to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csv_file: Option<String>,
    /// Where its rows come from: set on the `instance`, or from `class`.
    pub from: ComesFrom,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// SHA-256 of the model file's bytes, for a change's `expected_hash`.
    pub file_hash: String,
}

/// A row for reading, the longer tables in its cells only counted.
fn shown(row: Value, list: bool) -> Value {
    let cell = |cell: Value| match cell {
        Value::Array(inner) if inner.len() > NESTED_MOST => json!({ "count": inner.len() }),
        cell => cell,
    };
    match row {
        Value::Array(cells) if !list => Value::Array(cells.into_iter().map(cell).collect()),
        row if list => cell(row),
        row => row,
    }
}

/// The `table` of a model file or of the model a run ran, with that model and its text.
fn open(catalogue: &Catalogue, path: Option<String>, run: Option<String>, table: &str) -> Result<(OpenTable, Model, String), OperationError> {
    let (what, text, path) = model_text(catalogue, path, run.clone())?;
    let (model, _) = crate::libraries::load_either_what_can_be_read(catalogue, run.as_deref(), &path, &text)?;
    let table = model.open_table(table).map_err(|why| OperationError::not_found(format!("{what}: {why}")))?;
    Ok((table, model, text))
}

impl Operation for GetRows {
    const NAME: &'static str = "get_rows";
    const DESCRIPTION: &'static str = "Reads rows of a table or list with its columns and their types, a page at a time: all, those that match `where`, or the rows named.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetRowsInput;
    type Output = GetRowsOutput;

    fn run(catalogue: &Catalogue, input: GetRowsInput) -> Result<GetRowsOutput, OperationError> {
        let (table, model, text) = open(catalogue, input.path, input.run, &input.table)?;
        let list = table.is_list();
        let count = table.rows.len();
        let given = |range: &[Option<OwnValue>]| match rows_json(range) {
            Value::Array(rows) => rows.into_iter().map(|row| shown(row, list)).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let most = ROWS_MOST.min((CELLS_MOST / table.columns.columns.len().max(1)).max(1));
        let one_by_one = |places: &[usize]| -> (Vec<Value>, Vec<usize>) { (places.iter().flat_map(|place| given(&table.rows[*place..=*place])).collect(), places.iter().map(|place| place + 1).collect()) };
        let first = input.from.unwrap_or(1).max(1) - 1;
        let page = input.limit.unwrap_or(ROWS).clamp(1, most);
        let mut matching = None;
        let (rows, places, next) = match (&input.rows, &input.condition) {
            (Some(_), _) if input.from.is_some() || input.limit.is_some() || input.condition.is_some() => {
                return Err(OperationError::invalid_input("give either `rows` or `where`, `from` and `limit`, not both"));
            }
            (Some(wanted), _) if wanted.len() > most => return Err(OperationError::invalid_input(format!("that is {} rows: ask for at most {most} of this table at once", wanted.len()))),
            (Some(wanted), _) => {
                let wanted: Vec<usize> = wanted.iter().map(|row| table.row(row)).collect::<Result<_, _>>().map_err(|why| OperationError::not_found(format!("`{}`: {why}", input.table)))?;
                let (rows, places) = one_by_one(&wanted);
                (rows, places, None)
            }
            (None, Some(condition)) => {
                let found = model.rows_where(&table, condition).map_err(|why| OperationError::invalid_input(format!("`{}`, where: {why}", input.table)))?;
                matching = Some(found.len());
                // `from` is a place in the table here too, so a page begins at the first match from there.
                let found = &found[found.partition_point(|place| *place < first)..];
                let (rows, places) = one_by_one(&found[..page.min(found.len())]);
                (rows, places, found.get(page).map(|next| next + 1))
            }
            (None, None) => {
                let end = first.saturating_add(page).min(count);
                (given(table.rows.get(first..end).unwrap_or_default()), Vec::new(), (end < count).then_some(end + 1))
            }
        };
        let (from, class) = match &table.origin {
            Origin::Instance => (ComesFrom::Instance, None),
            Origin::Class(class) => (ComesFrom::Class, Some(class.clone())),
            Origin::BuiltIn => (ComesFrom::NotSet, None),
        };
        let columns = &table.columns.columns;
        Ok(GetRowsOutput {
            value_type: list.then(|| columns[0].kind.to_string()),
            columns: if list { Vec::new() } else { columns.iter().map(|column| ColumnOutput { heading: column.heading.text().to_string(), headed_by: column.heading.key(), value_type: column.kind.to_string() }).collect() },
            row_index: table.columns.index().filter(|_| !list).map(|index| columns[index].heading.text().to_string()),
            table: input.table,
            count,
            matching,
            rows,
            places,
            next,
            csv_file: table.csv_file.clone(),
            from,
            class,
            file_hash: crate::edit::hash(&text),
        })
    }
}

// --- Changing rows ---

// A cell to set. Not for the schema, whose field says it.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellInput {
    /// By its heading or place, `"#2"`. Left out for a list.
    pub column: Option<String>,
    /// By its entry in the row index or its place, `"#2"`.
    pub row: Value,
    /// `null` empties it.
    #[serde(default)]
    pub value: Value,
}

impl CellInput {
    /// Its address as a lookup writes it: `[Weld 1, Frame]`.
    fn address(&self) -> String {
        let row = plain(&self.row);
        self.column.as_ref().map_or_else(|| format!("[{row}]"), |column| format!("[{column}, {row}]"))
    }
}

/// A value without the quotes of a text.
fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

/// The most items a change's wording names.
const WORDED_MOST: usize = 3;

/// How the change history words cells set: `set Cycle times[Weld 1, Frame] 45s`.
pub(crate) fn cells_worded(table: &str, cells: &[CellInput]) -> String {
    let named: Vec<String> = cells.iter().take(WORDED_MOST).map(|cell| format!("{} {}", cell.address(), plain(&cell.value))).collect();
    let more = if cells.len() > WORDED_MOST { format!(" and {} more cells", cells.len() - WORDED_MOST) } else { String::new() };
    format!("set {table}{}{more}", named.join(", "))
}

pub(crate) fn rows_worded(count: usize) -> String {
    format!("{count} row{}", if count == 1 { "" } else { "s" })
}

pub(crate) fn removal_worded(table: &str, rows: &[Value]) -> String {
    let named: Vec<String> = rows.iter().take(WORDED_MOST).map(plain).collect();
    let more = if rows.len() > WORDED_MOST { format!(" and {} more", rows.len() - WORDED_MOST) } else { String::new() };
    format!("remove from {table} the row{} {}{more}", if rows.len() == 1 { "" } else { "s" }, named.join(", "))
}

/// The most cells that can't be set a refusal names, each looked for among all the rows.
const WRONG_MOST: usize = 20;

/// Puts `cells` into `rows`, the rows of `table` as its file writes them.
pub(crate) fn set_cells(table: &OpenTable, rows: &mut [Value], cells: &[CellInput]) -> Result<(), String> {
    let mut wrong = Vec::new();
    for cell in cells {
        if wrong.len() == WRONG_MOST {
            wrong.push("the cells after these weren't looked at".to_string());
            break;
        }
        let place = match (&cell.column, table.is_list()) {
            (Some(column), false) => table.column(column).map(Some),
            (None, true) => Ok(None),
            (Some(_), true) => Err("a list's values have no column: leave `column` out".to_string()),
            (None, false) => Err("name its `column`".to_string()),
        };
        match place.and_then(|column| Ok((table.row(&cell.row).map_err(|why| if table.is_list() { why } else { format!("{why}. add_rows adds one") })?, column))) {
            Ok((row, None)) => rows[row] = cell.value.clone(),
            Ok((row, Some(column))) => match &mut rows[row] {
                Value::Array(its) => {
                    if its.len() <= column {
                        its.resize(column + 1, Value::Null);
                    }
                    its[column] = cell.value.clone();
                }
                _ => wrong.push(format!("{}: that row isn't a list of cells: set the table's rows anew", cell.address())),
            },
            Err(why) => wrong.push(format!("{}: {why}", cell.address())),
        }
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}

/// Puts `given` into `rows` of `table` before the row `before`, or last.
pub(crate) fn add_rows(table: &OpenTable, rows: &mut Vec<Value>, given: &[Value], before: Option<&Value>) -> Result<(), String> {
    if !table.is_list() && table.columns.columns.is_empty() {
        return Err("it has no columns yet: set its `columns` first".to_string());
    }
    let at = before.map_or(Ok(rows.len()), |before| table.row(before))?;
    let row = |(place, row): (usize, &Value)| match row {
        // By its columns' headings, those left out empty.
        Value::Object(cells) if !table.is_list() => {
            let mut its = vec![Value::Null; table.columns.columns.len()];
            for (column, value) in cells {
                its[table.column(column).map_err(|why| format!("rows/{place}: {why}"))?] = value.clone();
            }
            Ok(Value::Array(its))
        }
        row => Ok(row.clone()),
    };
    let new: Vec<Value> = given.iter().enumerate().map(row).collect::<Result<_, String>>()?;
    rows.splice(at..at, new);
    Ok(())
}

/// Takes the rows `given` out of `rows`, those of `table`.
pub(crate) fn remove_rows(table: &OpenTable, rows: &mut Vec<Value>, given: &[Value]) -> Result<(), String> {
    let mut places: Vec<usize> = given.iter().map(|row| table.row(row)).collect::<Result<_, _>>()?;
    places.sort_unstable();
    if places.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("it names a row twice".to_string());
    }
    let mut next = places.into_iter().peekable();
    let mut place = 0;
    rows.retain(|_| {
        let goes = next.next_if_eq(&place).is_some();
        place += 1;
        !goes
    });
    Ok(())
}

/// The list the rows of `table` are in `attributes`, its owner's as the file writes them, copied there
/// first if they were inherited, or that of the table in the cell it names, emptied when `replacing`.
pub(crate) fn rows_in<'a>(table: &OpenTable, attributes: &'a mut Map<String, Value>, replacing: bool) -> Result<&'a mut Vec<Value>, String> {
    let whole = replacing && table.within.is_empty();
    if whole {
        attributes.insert(table.attribute.clone(), json!([]));
    } else if !attributes.contains_key(&table.attribute) {
        attributes.insert(table.attribute.clone(), rows_json(&table.whole));
    }
    let unread = || format!("its `{}` can't be read: set it as a whole first", table.attribute);
    let mut rows = attributes.get_mut(&table.attribute).and_then(Value::as_array_mut).ok_or_else(unread)?;
    if !whole && rows.len() != table.whole.len() {
        return Err(unread());
    }
    for (row, column) in &table.within {
        let mut cell = rows.get_mut(*row).ok_or_else(unread)?;
        if let Some(column) = column {
            let cells = cell.as_array_mut().ok_or_else(unread)?;
            if cells.len() <= *column {
                cells.resize(column + 1, Value::Null);
            }
            cell = &mut cells[*column];
        }
        if cell.is_null() {
            *cell = json!([]);
        }
        rows = cell.as_array_mut().ok_or_else(unread)?;
    }
    if replacing {
        rows.clear();
    }
    Ok(rows)
}

/// Rows written for the columns `before` as those of the columns `after`: a column keeps its cells by
/// its heading, one with a new heading takes those of the column gone from its place, as when it was
/// renamed, and any other begins empty. A row that didn't go with its columns stays as it is.
pub(crate) fn carried(rows: &mut [Value], before: &crabsim_model::Columns, after: &crabsim_model::Columns) {
    let kept = |heading: &crabsim_model::Heading, among: &crabsim_model::Columns| among.columns.iter().position(|column| column.heading.text() == heading.text());
    let from: Vec<Option<usize>> = after
        .columns
        .iter()
        .enumerate()
        .map(|(place, column)| kept(&column.heading, before).or_else(|| before.columns.get(place).filter(|gone| kept(&gone.heading, after).is_none()).map(|_| place)))
        .collect();
    if from.iter().enumerate().all(|(place, from)| *from == Some(place)) && before.columns.len() == after.columns.len() {
        return;
    }
    for row in rows {
        let Value::Array(cells) = row else { continue };
        if cells.len() == before.columns.len() {
            *cells = from.iter().map(|from| from.map_or(Value::Null, |from| cells[from].clone())).collect();
        }
    }
}

pub struct SetCells;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCellsInput {
    pub path: String,
    /// As get_rows takes it.
    pub table: String,
    pub cells: Vec<CellInput>,
    pub expected_hash: Option<String>,
}

impl Operation for SetCells {
    const NAME: &'static str = "set_cells";
    const DESCRIPTION: &'static str = "Sets cells of a table or values of a list. Inherited rows become its own, all of them.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetCellsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetCellsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetCells {
    fn asked(input: &SetCellsInput) -> Result<Asked, OperationError> {
        Ok(asked(&input.path, &input.expected_hash, &input.table, Change::SetCells { table: input.table.clone(), cells: input.cells.clone() }, input.cells.len()))
    }
}

fn asked(path: &str, expected_hash: &Option<String>, table: &str, change: Change, items: usize) -> Asked {
    Asked::new(path, expected_hash, vec![(table.to_string(), change)], items)
}

pub struct AddRows;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRowsInput {
    pub path: String,
    /// As get_rows takes it.
    pub table: String,
    /// Each a list of its cells by column, null for an empty one, or an object of them by heading; for
    /// a list, its values.
    pub rows: Option<Vec<Value>>,
    /// Instead, a file of them: JSON in your drafts folder, or CSV there or beside the crabsim file, its
    /// first line the headings in any order.
    pub file: Option<String>,
    /// The row to put them before: last if left out.
    pub before: Option<Value>,
    /// In place of the rows it has. A CSV file beside the crabsim file is then the table's `csv_file`.
    #[serde(default)]
    pub replace: bool,
    pub expected_hash: Option<String>,
}

impl Operation for AddRows {
    const NAME: &'static str = "add_rows";
    const DESCRIPTION: &'static str = "Adds rows to a table or values to a list, or replaces them, such as with a CSV file's.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = AddRowsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddRowsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddRows {
    fn asked(input: &AddRowsInput) -> Result<Asked, OperationError> {
        let rows = crate::edits::inline("rows", &input.rows)?;
        if input.replace && input.before.is_some() {
            return Err(OperationError::invalid_input("give `before` or `replace`, not both: with `replace` no row stays to put them before"));
        }
        // The table's from now on, once it has just what the file held.
        let csv_file = input.file.clone().filter(|_| input.replace);
        let change = Change::AddRows { table: input.table.clone(), rows: rows.to_vec(), before: input.before.clone(), replace: input.replace, csv_file };
        Ok(asked(&input.path, &input.expected_hash, &input.table, change, rows.len()))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut AddRowsInput) -> Result<Option<Given<()>>, OperationError> {
        match &input.file {
            Some(file) if input.rows.is_none() && file.to_ascii_lowercase().ends_with(".csv") => {
                let (contents, draft) = crate::drafts::csv(catalogue, file)?.split();
                input.rows = Some(rows_of_csv(catalogue, input, file, &contents)?);
                if draft.is_draft() {
                    input.file = None;
                }
                Ok(Some(draft))
            }
            _ => crate::edits::read_list(catalogue, "rows", &mut input.rows, &mut input.file),
        }
    }
}

/// The rows the CSV `file` holds for the table `input` names, or everything wrong with them.
fn rows_of_csv(catalogue: &Catalogue, input: &AddRowsInput, file: &str, contents: &[u8]) -> Result<Vec<Value>, OperationError> {
    let (table, _, _) = open(catalogue, Some(input.path.clone()), None, &input.table)?;
    if table.columns.columns.is_empty() {
        return Err(OperationError::invalid_input(format!("`{}` has no columns yet, whose headings and types say how to read `{file}`: set its `columns` first", input.table)));
    }
    let rows = crabsim_model::rows_of_csv(contents, &table.columns).map_err(|problems| {
        let said: Vec<String> = problems.iter().map(|problem| format!("`{file}`{problem}")).collect();
        OperationError::invalid_input(format!("{}. Nothing was changed", said.join("; ")))
    })?;
    match rows_json(&rows) {
        Value::Array(rows) => Ok(rows),
        _ => Ok(Vec::new()),
    }
}

pub struct RemoveRows;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRowsInput {
    pub path: String,
    /// As get_rows takes it.
    pub table: String,
    /// Each by its entry in the row index or its place, `"#2"`.
    pub rows: Vec<Value>,
    pub expected_hash: Option<String>,
}

impl Operation for RemoveRows {
    const NAME: &'static str = "remove_rows";
    const DESCRIPTION: &'static str = "Removes rows of a table or values of a list.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RemoveRowsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RemoveRowsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveRows {
    fn asked(input: &RemoveRowsInput) -> Result<Asked, OperationError> {
        Ok(asked(&input.path, &input.expected_hash, &input.table, Change::RemoveRows { table: input.table.clone(), rows: input.rows.clone() }, input.rows.len()))
    }
}

/// Puts `rows`, those of `table` in `model`, in the order `by` gives.
pub(crate) fn sort_rows(model: &Model, table: &OpenTable, rows: &mut Vec<Value>, by: &[String]) -> Result<(), String> {
    if !table.is_list() && by.is_empty() {
        return Err("name the columns to sort by".to_string());
    }
    let order = model.rows_in_order(table, by)?;
    let mut before = std::mem::take(rows);
    *rows = order.into_iter().map(|place| before[place].take()).collect();
    Ok(())
}

pub(crate) fn sorting_worded(table: &str, by: &[String]) -> String {
    match by {
        [] => format!("sort {table}"),
        by if by.iter().any(|by| by.trim().eq_ignore_ascii_case("descending")) => format!("sort {table} descending"),
        by => format!("sort {table} by {}", by.join(", ")),
    }
}

pub struct SortRows;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SortRowsInput {
    pub path: String,
    /// As get_rows takes it.
    pub table: String,
    /// The columns to sort by, the first deciding before the second: `Due`, `Due descending` or `#2`.
    /// For a list `[]` or `["descending"]`.
    pub by: Vec<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SortRows {
    const NAME: &'static str = "sort_rows";
    const DESCRIPTION: &'static str = "Puts the rows of a table or values of a list in order, empty cells last, rows alike staying as they were.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SortRowsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SortRowsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SortRows {
    fn asked(input: &SortRowsInput) -> Result<Asked, OperationError> {
        // One step, whatever it sorts by, a list's by nothing.
        Ok(asked(&input.path, &input.expected_hash, &input.table, Change::SortRows { table: input.table.clone(), by: input.by.clone() }, 1))
    }
}

// --- write_rows ---

pub struct WriteRows;

/// What parts the cells of a CSV file.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
pub enum Separator {
    #[serde(rename = ",")]
    Comma,
    #[serde(rename = ";")]
    Semicolon,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteRowsInput {
    /// A model file, or else `run`.
    pub path: Option<String>,
    /// A run, for the rows it began with.
    pub run: Option<String>,
    /// As get_rows takes it.
    pub table: String,
    /// A `.csv` beside the crabsim file.
    pub file: String,
    /// Whether to replace a file that is there.
    #[serde(default)]
    pub overwrite: bool,
    /// `;`, with a decimal comma, for a German Excel. As in the file there if left out, else `,`.
    pub separator: Option<Separator>,
}

#[derive(Serialize, JsonSchema)]
pub struct WriteRowsOutput {
    pub file: String,
    /// How many rows were written, without the headings.
    pub count: usize,
}

impl Operation for WriteRows {
    const NAME: &'static str = "write_rows";
    const DESCRIPTION: &'static str = "Writes all rows of a table or list to a CSV file, its headings first, for Excel. Changes no model.";
    const EFFECT: Effect = Effect::Destructive;
    type Input = WriteRowsInput;
    type Output = WriteRowsOutput;

    fn run(catalogue: &Catalogue, input: WriteRowsInput) -> Result<WriteRowsOutput, OperationError> {
        let file = &input.file;
        if !file.to_ascii_lowercase().ends_with(".csv") {
            return Err(OperationError::invalid_input(format!("`{file}` isn't a CSV file: name one ending in .csv, such as `times.csv`")));
        }
        let to = catalogue.project().beside().csv_file(file)?;
        let (table, _, _) = open(catalogue, input.path, input.run, &input.table)?;
        if table.columns.columns.is_empty() {
            return Err(OperationError::invalid_input(format!("`{}` has no columns yet, so there is nothing to write", input.table)));
        }
        if to.exists() && !input.overwrite {
            return Err(OperationError::invalid_input(format!("`{file}` is there already: give `overwrite` true to replace it, or another name. Nothing was written")));
        }
        let separator = match input.separator {
            Some(Separator::Comma) => ',',
            Some(Separator::Semicolon) => ';',
            None => std::fs::read(&to).map_or(',', |there| crabsim_model::csv_separator(&String::from_utf8_lossy(&there))),
        };
        let text = crabsim_model::csv_of_rows(&table.rows, &table.columns, separator).map_err(|why| OperationError::invalid_input(format!("`{}`: {why}. Nothing was written", input.table)))?;
        let written = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::model_files::write(&to, &text));
        written.map_err(|error| OperationError::run_error(format!("`{file}` can't be written, which a program that has it open, such as Excel, may prevent: {error}")))?;
        Ok(WriteRowsOutput { count: table.rows.len(), file: input.file })
    }
}

/// The type of the cell `table[column, row]` a command names, for reading what was typed as one: none
/// for a table the model doesn't have yet, or a column it hasn't.
pub(crate) fn cell_type(model: &crabsim_model::Model, table: &str, column: Option<&str>) -> Option<Type> {
    let table = model.open_table(table).ok()?;
    let place = column.map_or(Some(0), |column| table.column(column).ok())?;
    Some(table.columns.columns.get(place)?.kind.clone())
}
