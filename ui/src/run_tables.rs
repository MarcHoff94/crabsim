//! Tables and lists while the model runs (ADR 0044, spec issue 403, T12): which of the run's tables
//! one of the model is, its rows as the run has them at shown time, a change by hand made there too,
//! and the rows code made that the model is to keep. A run holds every cell as a number, a text, an
//! object or a class as its place among the model's. Plain Rust with no egui types, so it is tested
//! without a window.

use crate::tables::{cell, Cell, Edit, Opened, Row, Rows};
use crabsim::tables::{ClassTree, Contents, EMPTY};
use crabsim::{RunState, SetTo, SimTime, TableEdit, TableId, TableRows};
use crabsim_model::{AttributeTable, Model, OwnValue, Type};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// The model a run was made from and the run's state, which its tables' cells are read with.
#[derive(Clone, Copy)]
pub struct Run<'r> {
    pub model: &'r Model,
    pub texts: &'r AttributeTable,
    pub state: &'r RunState,
}

impl<'r> Run<'r> {
    /// The run's table by its id.
    pub fn table(&self, id: TableId) -> Option<&'r TableRows> {
        self.state.tables.get(id as usize)
    }

    /// The run's table that `table` of the model is. Of a class there is none, and one in a cell may
    /// be gone.
    pub fn find(&self, model_name: &str) -> Option<TableId> {
        let open = self.model.open_table(model_name).ok().filter(|table| table.instance)?;
        let object = self.model.instances.iter().position(|instance| instance.name == open.owner)? as u32;
        let mut id = if open.attribute == crabsim_model::Attribute::Rows.name() {
            self.state.tables.iter().find(|table| table.object == Some(object))?.table
        } else {
            self.own(object, &open.attribute)?
        };
        // Down through the cells it lies in, each row found by its entry, since code may have moved it.
        let mut columns = self.model.open_table(&open.owner).map(|table| table.columns).or_else(|_| self.model.open_table(&format!("{}.{}", open.owner, open.attribute)).map(|table| table.columns)).ok()?;
        let mut rows = open.whole.clone();
        for &(row, column) in &open.within {
            let contents = &self.table(id)?.rows;
            let list = columns.is_list();
            let index = columns.index().filter(|_| !list);
            let entry = index.and_then(|index| Some(self.number(&columns.columns[index].kind, cell(&rows, false, Cell { row, column: index })?, contents.shape().classes())));
            let place = match entry {
                Some(entry) => contents.row_with(entry)?,
                None => row as u32,
            };
            let at = column.unwrap_or(0);
            id = inner(contents, at, place as usize)?;
            let next = match cell(&rows, list, Cell { row, column: at }) {
                Some(OwnValue::List(rows)) => rows.clone(),
                _ => return (open.within.last() == Some(&(row, column))).then_some(id),
            };
            columns = columns.inside(at)?;
            rows = next;
        }
        Some(id)
    }

    /// The table in the attribute `name` of the object.
    fn own(&self, object: u32, name: &str) -> Option<TableId> {
        let at = self.state.object_attributes.binary_search_by_key(&object, |attributes| attributes.object).ok()?;
        let id = self.texts.id(name)?;
        let value = self.state.object_attributes[at].values.iter().find(|(attribute, _)| *attribute == id)?.1;
        (!value.is_nan()).then_some(value as TableId)
    }

    /// A cell as the model writes it. A table in it is its rows, and one that lies in itself, which
    /// going back can leave, ends there.
    fn value(&self, kind: &Type, value: f64, classes: &ClassTree, above: &mut Vec<TableId>) -> Row {
        if value.is_nan() {
            return None;
        }
        Some(match kind {
            Type::Table | Type::List(_) => {
                let id = value as TableId;
                if above.contains(&id) {
                    return None;
                }
                above.push(id);
                let rows = self.table(id).map(|table| self.rows_under(table, above)).unwrap_or_default();
                above.pop();
                OwnValue::List(rows.into())
            }
            Type::Bool => OwnValue::Bool(value != 0.0),
            Type::Time => OwnValue::Time(SimTime::from_millis(value.max(0.0) as u64)),
            Type::Share => OwnValue::Share(value),
            Type::Object(_) => OwnValue::Text(self.model.instances.get(value as usize)?.name.clone()),
            Type::Class(_) => OwnValue::Text(classes.name(value as u32)?.to_string()),
            Type::String | Type::Enum(_) => {
                let place = value as usize;
                let text = self.texts.texts.get(place).or_else(|| self.state.added_texts.get(place.checked_sub(self.texts.texts.len())?));
                OwnValue::Text(text.filter(|_| value >= 0.0)?.clone())
            }
            _ => OwnValue::Number(value),
        })
    }

    fn rows_under(&self, table: &TableRows, above: &mut Vec<TableId>) -> Vec<Row> {
        // What is to be saved, where code's rows are the table's own from now on.
        let contents = table.to_save.as_ref().unwrap_or(&table.rows);
        let shape = contents.shape();
        let list = is_list(contents);
        (0..contents.rows())
            .map(|row| {
                let mut cells = (0u32..).zip(shape.columns()).map(|(column, of)| self.value(&of.ty, contents.cell(column, row).unwrap_or(EMPTY), shape.classes(), above));
                if list { cells.next().flatten() } else { Some(OwnValue::List(cells.collect())) }
            })
            .collect()
    }

    /// A table's rows as the model writes them, whole.
    pub fn rows(&self, table: &TableRows) -> Rows {
        self.rows_under(table, &mut vec![table.table]).into()
    }

    /// One cell of a table at shown time, as the grid shows it: a table in it by how many rows it has.
    pub fn shown(&self, contents: &Contents, at: Cell) -> String {
        let Some(column) = contents.shape().columns().get(at.column) else { return String::new() };
        let value = contents.cell(at.column as u32, at.row as u32).unwrap_or(EMPTY);
        if matches!(column.ty, Type::Table | Type::List(_)) {
            let count = if value.is_nan() { 0 } else { self.table(value as TableId).map_or(0, |inner| inner.rows.rows()) };
            return if count == 0 { "empty".into() } else { crate::tables::count_words(count as usize, matches!(column.ty, Type::List(_))) };
        }
        // Code adds up shares and lengths, whose last digits say nothing.
        self.value(&column.ty, value, contents.shape().classes(), &mut Vec::new()).map_or_else(String::new, |value| crate::tables::shown(&column.ty, &value))
    }

    /// One cell as the model writes it.
    pub fn cell(&self, contents: &Contents, at: Cell) -> Row {
        let column = contents.shape().columns().get(at.column)?;
        self.value(&column.ty, contents.cell(at.column as u32, at.row as u32)?, contents.shape().classes(), &mut Vec::new())
    }

    fn number(&self, kind: &Type, value: &OwnValue, classes: &ClassTree) -> f64 {
        match (value, kind) {
            (OwnValue::Text(name), Type::Object(_)) => self.model.instances.iter().position(|instance| &instance.name == name).map_or(EMPTY, |at| at as f64),
            (OwnValue::Text(name), Type::Class(_)) => classes.named(name).map_or(EMPTY, f64::from),
            (value, kind) => self.texts.engine_value(value, kind),
        }
    }

    /// A value as the engine takes it by hand.
    fn set_to(&self, kind: &Type, value: &Row, classes: &ClassTree) -> SetTo {
        match (value, kind) {
            (None | Some(OwnValue::List(_)), _) => SetTo::Number(EMPTY),
            (Some(OwnValue::Text(text)), Type::String | Type::Enum(_)) => SetTo::Text(text.as_str().into()),
            (Some(value), kind) => SetTo::Number(self.number(kind, value, classes)),
        }
    }

    /// Every row anew, as the session takes them.
    pub fn whole(&self, contents: &Contents, rows: &[Row]) -> TableEdit {
        let shape = contents.shape();
        let mut cells = Vec::with_capacity(rows.len() * shape.columns().len());
        for row in rows {
            let list = is_list(contents);
            for (at, column) in shape.columns().iter().enumerate() {
                let value = match row {
                    value if list => value,
                    Some(OwnValue::List(cells)) => cells.get(at).unwrap_or(&None),
                    _ => &None,
                };
                cells.push(self.set_to(&column.ty, value, shape.classes()));
            }
        }
        TableEdit::Rows(cells.into())
    }

    /// An edit of the rows as the run has them, as the session takes it. Cells that are tables or
    /// lists aren't among those a run takes.
    pub fn edits(&self, contents: &Contents, edit: &Edit) -> Vec<TableEdit> {
        let shape = contents.shape();
        let mut edits = Vec::new();
        for (at, value) in &edit.set {
            if let Some(column) = shape.columns().get(at.column).filter(|column| !matches!(column.ty, Type::Table | Type::List(_))) {
                edits.push(TableEdit::SetCell { column: at.column as u32, row: at.row as u32, to: self.set_to(&column.ty, value, shape.classes()) });
            }
        }
        // From the last on, so those before keep their numbers.
        edits.extend(edit.remove.iter().rev().map(|&row| TableEdit::Delete(row as u32)));
        for row in edit.add.iter().flat_map(|(_, rows)| rows) {
            let cells: Vec<Row> = match row {
                value if is_list(contents) => vec![value.clone()],
                Some(OwnValue::List(cells)) => cells.to_vec(),
                _ => vec![None; shape.columns().len()],
            };
            edits.push(TableEdit::Append(shape.columns().iter().zip(&cells).map(|(column, value)| self.set_to(&column.ty, value, shape.classes())).collect()));
        }
        edits
    }

    /// The tables whose rows code made their own, each by its name with those rows: what the model is
    /// to keep. A table in a cell is kept with the one it lies in. `latest` is the model as its file
    /// has it, which may have changed since the run began.
    pub fn to_save(&self, latest: &Model) -> Vec<(String, Rows)> {
        let tables = &self.state.tables;
        if tables.iter().all(|table| table.to_save.is_none()) {
            return Vec::new();
        }
        let mut names: HashMap<TableId, String> = HashMap::new();
        for table in tables {
            if let Some(object) = table.object.and_then(|object| self.model.instances.get(object as usize)) {
                names.insert(table.table, object.name.clone());
            }
        }
        for attributes in &self.state.object_attributes {
            let Some(object) = self.model.instances.get(attributes.object as usize) else { continue };
            for &(id, value) in &attributes.values {
                if matches!(self.texts.kinds.get(usize::from(id)), Some(Type::Table | Type::List(_))) && !value.is_nan() {
                    names.insert(value as TableId, format!("{}.{}", object.name, self.texts.names[usize::from(id)]));
                }
            }
        }
        let mut lies_in: HashMap<TableId, TableId> = HashMap::new();
        for table in tables {
            let contents = table.to_save.as_ref().unwrap_or(&table.rows);
            for (column, of) in (0u32..).zip(contents.shape().columns()) {
                if matches!(of.ty, Type::Table | Type::List(_)) {
                    lies_in.extend(contents.column(column).iter().filter(|inner| !inner.is_nan()).map(|&inner| (inner as TableId, table.table)));
                }
            }
        }
        let mut kept: BTreeMap<TableId, ()> = BTreeMap::new();
        for table in tables.iter().filter(|table| table.to_save.is_some()) {
            let mut at = table.table;
            let mut seen = HashSet::new();
            while !names.contains_key(&at) && seen.insert(at) {
                let Some(&outer) = lies_in.get(&at) else { break };
                at = outer;
            }
            // One in a cell of a row code deleted is nobody's any more.
            if names.contains_key(&at) {
                kept.insert(at, ());
            }
        }
        kept.into_keys()
            .filter_map(|id| {
                let (name, rows) = (names.remove(&id)?, self.rows(self.table(id)?));
                // Gone from the model, or the same there already, as after a change by hand.
                latest.open_table(&name).is_ok_and(|table| table.rows != rows).then_some((name, rows))
            })
            .collect()
    }
}

/// Whether these are a list's: its one column is headed by nothing.
fn is_list(contents: &Contents) -> bool {
    matches!(contents.shape().columns(), [column] if column.label.is_empty())
}

/// The table in a cell.
pub fn inner(contents: &Contents, column: usize, row: usize) -> Option<TableId> {
    let of = contents.shape().columns().get(column)?;
    let value = contents.cell(column as u32, row as u32)?;
    (matches!(of.ty, Type::Table | Type::List(_)) && !value.is_nan()).then_some(value as TableId)
}

/// The rows of a table that the window shows: the model's, or a run's at shown time, whose values are
/// read as they come into view.
#[derive(Clone)]
pub enum Shown<'r> {
    Model(Rows),
    Run(Run<'r>, Arc<Contents>),
}

impl Shown<'_> {
    pub fn count(&self) -> usize {
        match self {
            Shown::Model(rows) => rows.len(),
            Shown::Run(_, contents) => contents.rows() as usize,
        }
    }

    pub fn text(&self, table: &Opened, at: Cell) -> String {
        match self {
            Shown::Model(rows) => {
                let Some(column) = table.columns.columns.get(at.column) else { return String::new() };
                match (cell(rows, table.is_list(), at), &column.kind) {
                    (Some(value), kind) => crate::tables::shown(kind, value),
                    (None, Type::Table | Type::List(_)) => "empty".into(),
                    (None, _) => String::new(),
                }
            }
            Shown::Run(run, contents) => run.shown(contents, at),
        }
    }

    pub fn value(&self, table: &Opened, at: Cell) -> Row {
        match self {
            Shown::Model(rows) => cell(rows, table.is_list(), at).cloned(),
            Shown::Run(run, contents) => run.cell(contents, at),
        }
    }

    /// Every row as the model writes them: of a run, all of them read, as a paste or copy needs.
    pub fn rows(&self) -> Rows {
        match self {
            Shown::Model(rows) => rows.clone(),
            Shown::Run(run, contents) => {
                let table = TableRows { table: TableId::MAX, object: None, rows: contents.clone(), to_save: None, reset_to_default: true, row_limit: 0, csv: Default::default() };
                run.rows(&table)
            }
        }
    }
}
