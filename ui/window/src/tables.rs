//! Tables and lists in the window (ADR 0044, spec issue 403, T12): what a table's window shows of
//! its columns and rows, a cell as it is shown, typed and copied, what a paste from a spreadsheet
//! makes, and what a change is as calls of the catalogue's operations. Plain Rust with no egui
//! types, so it is tested without a window. A table while the model runs is [`crate::run_tables`]'s,
//! and its columns' fields are [`crate::table_columns`]'s.

use crate::orders::{self, Orders};
use crate::pick::{Entries, Entry};
use crate::value_types;
use crabsim::time::format_time_exact;
use crabsim::SimTime;
use crabsim_model::tables::{rows_json, Columns, Heading, TableColumn};
use crabsim_model::{coerce, is_table, own_name, Attribute, Model, Origin, OwnValue, Type, BUILT_IN_CLASSES, BUILT_IN_MU_CLASS, ORDER_LIST};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// A table's row, a list of its cells, or a list's value, as the model holds it.
pub type Row = Option<OwnValue>;
pub type Rows = Arc<[Row]>;

/// Where a cell is, counted from 0. A list's values are in column 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
}

/// A table or list as the window shows it, read from the model once for each version of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    /// Whether it is an instance's or a class's.
    pub instance: bool,
    pub owner: String,
    /// The attribute of the owner's its rows are in: `rows`, or one of the user's own.
    pub attribute: String,
    /// Whether it lies in a cell of another table.
    pub nested: bool,
    pub columns: Columns,
    pub rows: Rows,
    pub rows_from: Origin,
    /// Where its columns, or the type of a list's values, are given: none for a table in a cell.
    pub columns_from: Option<Origin>,
    /// Whether a class of the user's own stands above it, which Restore goes back to.
    pub class_gives: bool,
    /// Whether columns of its own can be taken back to ones above it, which an order list always has.
    pub columns_above: bool,
    /// Whether Reset takes back what code did to its rows.
    pub reset_to_default: bool,
    /// The CSV file it remembers, which reading and writing one begin from.
    pub file: Option<String>,
    /// What its columns say of the orders in it, for an order list that has them, and who works it
    /// off ([`crate::orders`]).
    pub orders: Option<Arc<Orders>>,
}

impl Opened {
    /// The table called `name`, as [`Model::open_table`] finds it.
    pub fn read(model: &Model, name: &str) -> Result<Opened, String> {
        let table = model.open_table(name)?;
        let place = || model.instances.iter().position(|instance| instance.name == table.owner);
        let resolved = if table.instance { place().and_then(|index| model.resolve(index)) } else { model.resolve_class(&table.owner) };
        let nested = !table.within.is_empty();
        let own = table.attribute != Attribute::Rows.name();
        let (mut columns_from, mut reset_to_default) = (None, true);
        if let Some(resolved) = &resolved {
            if own {
                let declared = resolved.own(&table.attribute);
                columns_from = declared.map(|own| Origin::Class(own.declared_by.clone()));
                reset_to_default = declared.and_then(|own| own.table.as_ref()?.reset_to_default).unwrap_or(true);
            } else {
                columns_from = Some(resolved.origin(if table.is_list() { Attribute::ValueType } else { Attribute::Columns }).clone());
                reset_to_default = resolved.attributes.reset_to_default.unwrap_or(true);
            }
        }
        let above = if table.instance { place().map(|index| model.instances[index].class.as_str()) } else { model.class(&table.owner).map(|class| class.parent.as_str()) };
        // One of the user's own has its class's, but for the class that declares it.
        let declares = !table.instance && columns_from == Some(Origin::Class(table.owner.clone()));
        let class_gives = if own { !declares } else { above.is_some_and(|class| model.class(class).is_some()) };
        let class = if table.instance { above } else { Some(table.owner.as_str()) };
        let is_orders = !own && !nested && class.is_some_and(|class| model.is_order_list(class));
        let orders = is_orders.then(|| Orders::of(&table.columns)).flatten().map(|orders| {
            Arc::new(if table.instance { Orders { sources: orders::sources_of(model, &table.owner), of_class: false, ..orders } } else { orders })
        });
        // An order list has crabsim's columns until the model gives it others.
        let given = model.class(ORDER_LIST).is_some_and(|class| class.attributes.columns.is_some());
        let columns_from = columns_from.map(|from| if from == Origin::Class(ORDER_LIST.into()) && !given { Origin::BuiltIn } else { from });
        // What a class sets itself is set here, as on an instance.
        let here = |origin: Origin| if origin == Origin::Class(table.owner.clone()) && !table.instance { Origin::Instance } else { origin };
        Ok(Opened {
            instance: table.instance,
            nested,
            rows_from: here(table.origin.clone()),
            columns_from: columns_from.filter(|_| !nested).map(here),
            class_gives,
            columns_above: class_gives || is_orders,
            orders,
            reset_to_default,
            file: table.csv_file,
            owner: table.owner,
            attribute: table.attribute,
            columns: table.columns,
            rows: table.rows,
        })
    }

    pub fn is_list(&self) -> bool {
        self.columns.is_list()
    }

    /// Whether it has nowhere to keep the CSV file it was read from: only one that is an object, or a
    /// class of them, has.
    pub fn remembers_no_file(&self) -> bool {
        self.nested || self.is_own()
    }

    /// Whether it is an attribute of the user's own of an object or class.
    pub fn is_own(&self) -> bool {
        self.attribute != Attribute::Rows.name()
    }
}

/// The cell at `at`, none for an empty one.
pub fn cell(rows: &[Row], list: bool, at: Cell) -> Option<&OwnValue> {
    match rows.get(at.row)? {
        value if list => value.as_ref(),
        Some(OwnValue::List(cells)) => cells.get(at.column)?.as_ref(),
        _ => None,
    }
}

/// How many rows, in words.
pub fn count_words(count: usize, list: bool) -> String {
    format!("{count} {}{}", if list { "value" } else { "row" }, if count == 1 { "" } else { "s" })
}

// ---------- A cell as text ----------

/// Up to how long a time is shown in seconds alone, as cycle times are said.
const IN_SECONDS: u64 = 600_000;

/// A time in a cell: `50 s`, `47.5 s`, and from ten minutes on `0:45:00`.
pub fn time_text(time: SimTime) -> String {
    let millis = time.as_millis();
    if millis < IN_SECONDS { format!("{} s", value_types::number(millis as f64 / 1000.0)) } else { format_time_exact(time) }
}

/// A cell's value of type `kind` as the grid shows it.
pub fn shown(kind: &Type, value: &OwnValue) -> String {
    match (value, kind) {
        (OwnValue::List(rows), kind) if rows.is_empty() || !matches!(kind, Type::Table | Type::List(_)) => "empty".to_string(),
        (OwnValue::List(rows), kind) => count_words(rows.len(), matches!(kind, Type::List(_))),
        (OwnValue::Time(time), _) => time_text(*time),
        (OwnValue::Number(value), kind) => match value_types::unit(kind) {
            "" => value_types::number(*value),
            unit => format!("{} {unit}", value_types::number(*value)),
        },
        (OwnValue::Share(value), _) => crabsim_model::types::share_written(*value),
        (value, _) => value.written(),
    }
}

/// The same as its field begins with, to type on.
pub fn typed_as(kind: &Type, value: Option<&OwnValue>) -> String {
    match value {
        None | Some(OwnValue::List(_)) => String::new(),
        Some(OwnValue::Number(value)) => value_types::number(*value),
        Some(value) => shown(kind, value),
    }
}

/// The same as a spreadsheet reads it: a time as `0:01:05`, a number without its unit.
pub fn copied(kind: &Type, value: Option<&OwnValue>) -> String {
    match value {
        Some(OwnValue::Time(time)) => format_time_exact(*time),
        value => typed_as(kind, value),
    }
}

/// What a field of type `kind` offers and takes: the model's objects and classes and an enum's
/// words, looked through once for each type.
pub struct Names<'m> {
    model: &'m Model,
    found: RefCell<HashMap<String, Found>>,
}

/// The names a type can be, with each in small letters, and by a class's own name without its
/// folders, to find it as typed.
type Found = Rc<(Entries, HashMap<String, Option<usize>>)>;

impl<'m> Names<'m> {
    pub fn new(model: &'m Model) -> Names<'m> {
        Names { model, found: RefCell::default() }
    }

    pub fn model(&self) -> &'m Model {
        self.model
    }

    fn found(&self, kind: &Type) -> Found {
        if let Some(found) = self.found.borrow().get(&kind.to_string()) {
            return found.clone();
        }
        let entries = names_of(self.model, kind);
        let mut places: HashMap<String, Option<usize>> = HashMap::with_capacity(entries.len());
        // Two that differ only in their folders or in case are found whole alone.
        for (place, entry) in entries.iter().enumerate() {
            places.entry(own_name(&entry.value).to_lowercase()).and_modify(|known| *known = None).or_insert(Some(place));
        }
        for (place, entry) in entries.iter().enumerate() {
            places.insert(entry.value.clone(), Some(place));
        }
        let found: Found = Rc::new((entries, places));
        self.found.borrow_mut().insert(kind.to_string(), found.clone());
        found
    }

    /// What a field of this type offers: empty for one that is typed.
    pub fn offered(&self, kind: &Type) -> Entries {
        self.found(kind).0.clone()
    }

    /// The name of this type that was typed, in the case the model has it.
    pub fn find(&self, kind: &Type, typed: &str) -> Option<String> {
        let found = self.found(kind);
        let place = found.1.get(typed).or_else(|| found.1.get(&typed.to_lowercase())).copied().flatten()?;
        Some(found.0[place].value.clone())
    }
}

/// The objects, classes or words a value of type `kind` can be.
fn names_of(model: &Model, kind: &Type) -> Entries {
    let is_a = |class: &str, of: &str| class == of || model.chain(class).is_some_and(|(chain, built_in)| built_in == of || chain.iter().any(|class| class.name == of));
    Arc::new(match kind {
        Type::Object(of) => {
            // An object's class is looked at once, however many objects it has.
            let mut known: HashMap<&str, bool> = HashMap::new();
            let fits = |class: &'_ str| of.as_ref().is_none_or(|of| is_a(class, of));
            model
                .instances
                .iter()
                .filter(|instance| *known.entry(instance.class.as_str()).or_insert_with(|| fits(&instance.class)))
                .map(|instance| Entry::new(instance.name.clone(), own_name(&instance.class)))
                .collect()
        }
        Type::Class(of) => {
            let own = model.classes.iter().filter(|class| !class.refines_built_in()).map(|class| class.name.as_str());
            let fits = |class: &&str| of.as_ref().is_none_or(|of| is_a(class, of));
            let about = |class: &str| model.class(class).map_or("built in", |class| own_name(&class.parent)).to_string();
            own.chain(BUILT_IN_CLASSES).filter(fits).map(|class| Entry::new(class, about(class))).collect()
        }
        Type::Enum(name) => model.enum_words(name).unwrap_or_default().into_iter().map(|word| Entry::new(word, "")).collect(),
        Type::Bool => vec![Entry::new("true", ""), Entry::new("false", "")],
        _ => Vec::new(),
    })
}

/// What was typed into a cell of type `kind`, or pasted there, as a value: none for nothing. A
/// decimal comma is one, as a German spreadsheet writes numbers.
pub fn read(kind: &Type, typed: &str, names: &Names) -> Result<Row, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    let value = match kind {
        Type::Table | Type::List(_) => return Err("open the table in this cell to change what is in it".into()),
        Type::Object(_) | Type::Class(_) | Type::Enum(_) => {
            let what = match kind {
                Type::Object(None) => "object".to_string(),
                Type::Object(Some(of)) => format!("object of class {}", own_name(of)),
                Type::Class(Some(of)) if of == BUILT_IN_MU_CLASS => "MU class".to_string(),
                Type::Class(_) => "class".to_string(),
                kind => return names.find(kind, typed).map(|word| Some(OwnValue::Text(word))).ok_or_else(|| format!("`{typed}` is no {kind}")),
            };
            json!(names.find(kind, typed).ok_or_else(|| format!("there is no {what} `{typed}`"))?)
        }
        Type::Bool => value_types::read(kind, &typed.to_lowercase()).map_err(|_| format!("`{typed}` isn't true or false"))?,
        Type::Int | Type::Float | Type::Time | Type::Length | Type::Speed | Type::Angle | Type::Share if typed.contains(',') && !typed.contains('.') => {
            value_types::read(kind, &typed.replacen(',', ".", 1)).map_err(|why| why.replacen(&typed.replacen(',', ".", 1), typed, 1))?
        }
        kind => value_types::read(kind, typed)?,
    };
    let given = match &value {
        Value::Bool(value) => OwnValue::Bool(*value),
        Value::Number(number) => OwnValue::Number(number.as_f64().unwrap_or_default()),
        value => OwnValue::Text(value.as_str().unwrap_or_default().to_string()),
    };
    coerce(&given, kind).map(Some).ok_or_else(|| format!("`{typed}` isn't {}", crabsim_model::types::with_article(kind)))
}

// ---------- Changing rows ----------

/// Which column rows are sorted by, and which way (ADR 0047).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortBy {
    pub column: usize,
    pub descending: bool,
}

impl SortBy {
    /// As `sort_rows` takes it, a list's values having no column to name.
    fn written(self, list: bool) -> Vec<String> {
        match (list, self.descending) {
            (true, false) => Vec::new(),
            (true, true) => vec!["descending".into()],
            (false, false) => vec![format!("#{}", self.column + 1)],
            (false, true) => vec![format!("#{} descending", self.column + 1)],
        }
    }
}

/// Rows sorted: by what, and the place each row had before.
#[derive(Debug, Clone, PartialEq)]
pub struct Sorted {
    pub by: SortBy,
    pub places: Arc<[usize]>,
}

/// The edit that sorts `rows` of the table called `name`, none where they are in that order. Takes
/// up to 50 ms for 100,000 rows, so it is worked out away from the drawing thread.
pub fn sorted(model: &Model, name: &str, rows: &Rows, by: SortBy) -> Result<Option<Edit>, String> {
    let mut table = model.open_table(name)?;
    table.rows = rows.clone();
    let places = model.rows_in_order(&table, &by.written(table.is_list()))?;
    Ok((!places.is_sorted()).then(|| Edit { sorted: Some(Sorted { by, places: places.into() }), ..Edit::default() }))
}

/// A change to a table's rows by hand, one gesture: the rows sorted, or cells set, then rows taken
/// out, then rows put in before a place of what is left.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Edit {
    pub sorted: Option<Sorted>,
    pub set: Vec<(Cell, Row)>,
    /// In order.
    pub remove: Vec<usize>,
    pub add: Option<(usize, Vec<Row>)>,
}

impl Edit {
    pub fn set(at: Cell, value: Row) -> Edit {
        Edit { set: vec![(at, value)], ..Edit::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.sorted.is_none() && self.set.is_empty() && self.remove.is_empty() && self.add.as_ref().is_none_or(|(_, rows)| rows.is_empty())
    }

    /// Whether it only sets cells, so that every row stays where it is.
    pub fn only_sets(&self) -> bool {
        !self.set.is_empty() && self.sorted.is_none() && self.remove.is_empty() && self.add.is_none()
    }

    /// The rows after it, of a table of `width` columns, or a list with none.
    pub fn made(&self, rows: &[Row], width: Option<usize>) -> Rows {
        let mut rows = match &self.sorted {
            Some(sorted) if sorted.places.len() == rows.len() => sorted.places.iter().map(|&place| rows[place].clone()).collect(),
            _ => rows.to_vec(),
        };
        // A row's cells at once, however many of them are set.
        let mut by_row: BTreeMap<usize, Vec<(usize, &Row)>> = BTreeMap::new();
        for (at, value) in &self.set {
            by_row.entry(at.row).or_default().push((at.column, value));
        }
        for (row, set) in by_row {
            let Some(row) = rows.get_mut(row) else { continue };
            let Some(width) = width else {
                *row = set.last().and_then(|(_, value)| (*value).clone());
                continue;
            };
            let mut cells: Vec<Row> = match row {
                Some(OwnValue::List(cells)) => cells.to_vec(),
                _ => Vec::new(),
            };
            cells.resize(width.max(cells.len()), None);
            for (column, value) in set {
                if let Some(cell) = cells.get_mut(column) {
                    *cell = value.clone();
                }
            }
            *row = Some(OwnValue::List(cells.into()));
        }
        if !self.remove.is_empty() {
            let gone: HashSet<usize> = self.remove.iter().copied().collect();
            let mut place = 0;
            rows.retain(|_| {
                place += 1;
                !gone.contains(&(place - 1))
            });
        }
        if let Some((before, added)) = &self.add {
            let before = (*before).min(rows.len());
            rows.splice(before..before, added.iter().cloned());
        }
        rows.into()
    }

    /// The same on the model's rows `now`, where it was made on a run's rows `seen`: each row found
    /// by its entry, without a row index by its place while there are as many. What it says of rows
    /// the model hasn't is left out, and how many.
    pub fn in_rows(&self, table: &Opened, seen: &Seen, now: &[Row]) -> (Edit, usize) {
        let index = table.columns.index().filter(|_| !table.is_list());
        let known: HashMap<String, usize> = match index {
            Some(column) => (0..now.len()).filter_map(|row| Some((entry_key(cell(now, false, Cell { row, column })?), row))).collect(),
            None => HashMap::new(),
        };
        let place = |row: usize| match index {
            Some(_) => known.get(&entry_key(seen.entries.get(&row)?.as_ref()?)).copied(),
            None => (seen.count == now.len()).then_some(row),
        };
        let mut left_out = HashSet::new();
        let mut found = |row: usize| {
            let at = place(row);
            if at.is_none() {
                left_out.insert(row);
            }
            at
        };
        let set = self.set.iter().filter_map(|(at, value)| Some((Cell { row: found(at.row)?, ..*at }, value.clone()))).collect();
        let mut remove: Vec<usize> = self.remove.iter().filter_map(|&row| found(row)).collect();
        remove.sort_unstable();
        // A run takes new rows last.
        let add = self.add.as_ref().map(|(_, rows)| (now.len() - remove.len(), rows.clone()));
        (Edit { set, remove, add, ..Edit::default() }, left_out.len())
    }

    /// As calls of the catalogue's operations on the table called `name`, whose rows are `rows`
    /// before it. Rows are found by their place, a few cells by their entries, as the history then
    /// names them, where those find the same row.
    pub fn calls(&self, name: &str, table: &Opened, rows: &[Row]) -> Vec<(&'static str, Value)> {
        let mut calls = Vec::new();
        if let Some(sorted) = &self.sorted {
            calls.push(("sort_rows", json!({ "table": name, "by": sorted.by.written(table.is_list()) })));
        }
        let few = self.set.len() <= NAMED;
        if !self.set.is_empty() {
            let index = table.columns.index().filter(|_| !table.is_list() && few);
            let row = |row: usize| {
                let entry = index.and_then(|column| cell(rows, false, Cell { row, column }));
                let finds_it = |entry: &&OwnValue| !matches!(entry, OwnValue::Text(text) if text.starts_with('#') || text.trim() != text) && first_with(rows, index, entry) == Some(row);
                entry.filter(finds_it).map_or_else(|| json!(format!("#{}", row + 1)), value_json)
            };
            let column = |at: usize| {
                let heading = table.columns.columns.get(at).map(|column| column.heading.text()).filter(|heading| few && !heading.starts_with('#'));
                heading.map_or_else(|| format!("#{}", at + 1), str::to_string)
            };
            let cell = |(at, value): &(Cell, Row)| {
                let mut cell = json!({ "row": row(at.row), "value": value.as_ref().map_or(Value::Null, value_json) });
                if !table.is_list() {
                    cell["column"] = json!(column(at.column));
                }
                cell
            };
            calls.push(("set_cells", json!({ "table": name, "cells": self.set.iter().map(cell).collect::<Vec<_>>() })));
        }
        if !self.remove.is_empty() {
            let gone: Vec<Value> = self.remove.iter().map(|at| json!(format!("#{}", at + 1))).collect();
            calls.push(("remove_rows", json!({ "table": name, "rows": gone })));
        }
        if let Some((before, added)) = &self.add
            && !added.is_empty()
        {
            let mut call = json!({ "table": name, "rows": rows_json(added) });
            if *before < rows.len() - self.remove.len() {
                call["before"] = json!(format!("#{}", before + 1));
            }
            calls.push(("add_rows", call));
        }
        calls
    }

    /// The rows it names.
    pub fn touched(&self) -> impl Iterator<Item = usize> + '_ {
        self.set.iter().map(|(at, _)| at.row).chain(self.remove.iter().copied())
    }

    /// This edit and `next`, made right after it, as one, where both only set cells.
    pub fn joined(&mut self, next: &Edit) -> bool {
        let joins = self.only_sets() && next.only_sets();
        if joins {
            self.set.extend(next.set.iter().cloned());
        }
        joins
    }
}

/// What an edit of a run's rows was made on: how many there were, and the entry in the row index of
/// each row it names.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seen {
    pub count: usize,
    pub entries: HashMap<usize, Row>,
}

/// How many cells a change names by their row's entry, as the history words them.
const NAMED: usize = 3;

/// One value as a model file writes it.
fn value_json(value: &OwnValue) -> Value {
    match rows_json(std::slice::from_ref(&Some(value.clone()))) {
        Value::Array(mut written) => written.pop().unwrap_or_default(),
        _ => Value::Null,
    }
}

/// What an entry is found by: its text, a text and a number that read the same apart.
fn entry_key(entry: &OwnValue) -> String {
    match entry {
        OwnValue::Text(text) => format!("\"{text}"),
        entry => entry.written(),
    }
}

/// The rows of the outermost table with `rows` as those of the table in the cell that `within` leads
/// to, each its row and its column, no column in a list.
pub fn with_inner(whole: &[Row], within: &[(usize, Option<usize>)], rows: &[Row]) -> Rows {
    let Some(((row, column), further)) = within.split_first() else { return rows.into() };
    let at = Cell { row: *row, column: column.unwrap_or(0) };
    let inner = match cell(whole, column.is_none(), at) {
        Some(OwnValue::List(inner)) => inner.clone(),
        _ => [].into(),
    };
    let width = column.and_then(|column| match whole.get(*row) {
        Some(Some(OwnValue::List(cells))) => Some(cells.len().max(column + 1)),
        _ => Some(column + 1),
    });
    Edit::set(at, Some(OwnValue::List(with_inner(&inner, further, rows)))).made(whole, width)
}

fn first_with(rows: &[Row], index: Option<usize>, entry: &OwnValue) -> Option<usize> {
    let column = index?;
    (0..rows.len()).find(|&row| cell(rows, false, Cell { row, column }) == Some(entry))
}

/// Two rows with one entry in the row index, which finds one row, said as a problem.
pub fn same_entries(rows: &[Row], columns: &Columns) -> Option<String> {
    let index = columns.index().filter(|_| !columns.is_list())?;
    let kind = &columns.columns[index].kind;
    let mut known: HashMap<String, usize> = HashMap::with_capacity(rows.len());
    for row in 0..rows.len() {
        let Some(entry) = cell(rows, false, Cell { row, column: index }) else { continue };
        if let Some(first) = known.insert(copied(kind, Some(entry)), row) {
            return Some(twice(first, row, entry, &columns.columns[index]));
        }
    }
    None
}

/// Whether an edit gives the row index new entries.
fn touches_index(edit: &Edit, columns: &Columns) -> bool {
    let Some(index) = columns.index().filter(|_| !columns.is_list()) else { return false };
    edit.set.iter().any(|(at, value)| at.column == index && value.is_some()) || edit.add.as_ref().is_some_and(|(_, rows)| (0..rows.len()).any(|row| cell(rows, false, Cell { row, column: index }).is_some()))
}

/// What is wrong with an edit before it is asked for, where the model would only say so once saved:
/// two rows with one entry, or more rows than the table may have.
pub fn refused(edit: &Edit, rows: &[Row], columns: &Columns, limit: Option<u64>) -> Option<String> {
    let after = rows.len() - edit.remove.len() + edit.add.as_ref().map_or(0, |(_, rows)| rows.len());
    let limit = limit.unwrap_or(u64::from(crabsim::tables::ROW_LIMIT));
    if after > rows.len() && after as u64 > limit {
        return Some(format!("It would have {}, and its row limit is {limit}", count_words(after, columns.is_list())));
    }
    if !touches_index(edit, columns) {
        return None;
    }
    let after = edit.made(rows, Some(columns.columns.len()));
    // One typed is compared with each row, which costs far less than looking all of them up.
    match edit.set.as_slice() {
        [(at, Some(entry))] if edit.add.is_none() && edit.remove.is_empty() => {
            let twin = (0..after.len()).find(|&row| row != at.row && cell(&after, false, Cell { row, column: at.column }) == Some(entry))?;
            Some(twice(twin.min(at.row), twin.max(at.row), entry, &columns.columns[at.column]))
        }
        _ => same_entries(&after, columns),
    }
}

fn twice(first: usize, second: usize, entry: &OwnValue, column: &TableColumn) -> String {
    format!("Rows {} and {} would both have {} in the column {}, whose entries each find one row", first + 1, second + 1, shown(&column.kind, entry), column.heading.text())
}

/// A row with nothing in it but the cell at `column`.
pub fn row_with(columns: &Columns, column: usize, value: Row) -> Row {
    if columns.is_list() {
        return value;
    }
    let mut cells = vec![None; columns.columns.len()];
    if let Some(cell) = cells.get_mut(column) {
        *cell = value;
    }
    Some(OwnValue::List(cells.into()))
}

// ---------- Selecting ----------

/// The cells selected: a rectangle from where it was begun to where it went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub from: Cell,
    pub to: Cell,
}

/// A way of moving through a grid by the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Up,
    Down,
    Left,
    Right,
    /// By as many rows as show.
    PageUp(usize),
    PageDown(usize),
    /// To the first or last column.
    RowStart,
    RowEnd,
    /// To the first or last row.
    Top,
    Bottom,
}

impl Selection {
    pub fn at(cell: Cell) -> Selection {
        Selection { from: cell, to: cell }
    }

    pub fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.from.row.min(self.to.row)..=self.from.row.max(self.to.row)
    }

    pub fn columns(&self) -> std::ops::RangeInclusive<usize> {
        self.from.column.min(self.to.column)..=self.from.column.max(self.to.column)
    }

    pub fn holds(&self, cell: Cell) -> bool {
        self.rows().contains(&cell.row) && self.columns().contains(&cell.column)
    }

    pub fn is_one(&self) -> bool {
        self.from == self.to
    }

    /// Moved in a grid of `rows` rows, the one to add beneath them included, and `columns` columns,
    /// or with `stretch` its end alone.
    pub fn moved(self, go: Go, rows: usize, columns: usize, stretch: bool) -> Selection {
        let (last_row, last_column) = (rows.saturating_sub(1), columns.saturating_sub(1));
        let Cell { row, column } = self.to;
        let to = match go {
            Go::Up => Cell { row: row.saturating_sub(1), column },
            Go::Down => Cell { row: row + 1, column },
            Go::Left => Cell { row, column: column.saturating_sub(1) },
            Go::Right => Cell { row, column: column + 1 },
            Go::PageUp(by) => Cell { row: row.saturating_sub(by), column },
            Go::PageDown(by) => Cell { row: row + by, column },
            Go::RowStart => Cell { row, column: 0 },
            Go::RowEnd => Cell { row, column: last_column },
            Go::Top => Cell { row: 0, column },
            Go::Bottom => Cell { row: last_row, column },
        };
        let to = Cell { row: to.row.min(last_row), column: to.column.min(last_column) };
        if stretch { Selection { from: self.from, to } } else { Selection::at(to) }
    }

    /// The same in a grid that may have become smaller.
    pub fn within(self, rows: usize, columns: usize) -> Option<Selection> {
        let fit = |cell: Cell| Cell { row: cell.row.min(rows.saturating_sub(1)), column: cell.column.min(columns.saturating_sub(1)) };
        (rows > 0 && columns > 0).then(|| Selection { from: fit(self.from), to: fit(self.to) })
    }
}

/// Where each row of a grid begins, some with a table unfolded under them. Worked out in `f64`, since
/// a row far down lies further than an `f32` places to the pixel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RowPlaces {
    pub height: f64,
    /// How tall what is unfolded under a row is.
    pub under: BTreeMap<usize, f64>,
}

impl RowPlaces {
    pub fn top(&self, row: usize) -> f64 {
        row as f64 * self.height + self.under.range(..row).map(|(_, height)| height).sum::<f64>()
    }

    /// The row that lies at `y`, or whose unfolded table does.
    pub fn row_at(&self, y: f64) -> usize {
        let y = y.max(0.0);
        let mut above = 0.0;
        for (&row, &height) in &self.under {
            // Up to the end of the row itself every row is as tall as any.
            if y < (row + 1) as f64 * self.height + above {
                break;
            }
            if y < (row + 1) as f64 * self.height + above + height {
                return row;
            }
            above += height;
        }
        ((y - above) / self.height) as usize
    }
}

// ---------- Copying and pasting ----------

/// The cells selected as a spreadsheet pastes them: tabs between cells, a line each row.
pub fn copy(rows: &[Row], columns: &Columns, selection: Selection) -> String {
    let list = columns.is_list();
    let mut text = String::new();
    for row in selection.rows().take_while(|&row| row < rows.len()) {
        for column in selection.columns() {
            if column > *selection.columns().start() {
                text.push('\t');
            }
            let kind = columns.columns.get(column).map_or(&Type::String, |column| &column.kind);
            let cell = copied(kind, cell(rows, list, Cell { row, column }));
            if cell.contains(['\t', '\n', '\r', '"']) {
                text.push('"');
                text.push_str(&cell.replace('"', "\"\""));
                text.push('"');
            } else {
                text.push_str(&cell);
            }
        }
        text.push('\n');
    }
    text
}

/// The cells of what a spreadsheet copied: lines of cells between tabs, one holding a tab, a line
/// break or a quote in quotes.
pub fn cells_of(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut cell) = (Vec::new(), String::new());
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' if cell.is_empty() => {
                // One that nothing closes is a character like any other.
                let Some((inside, end)) = quoted(&text[at + 1..]) else {
                    cell.push('"');
                    continue;
                };
                cell = inside;
                while chars.next_if(|(next, _)| *next < at + 1 + end).is_some() {}
            }
            '\r' if chars.peek().is_some_and(|(_, next)| *next == '\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\t' => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    while rows.last().is_some_and(|row: &Vec<String>| row.iter().all(|cell| cell.trim().is_empty())) {
        rows.pop();
    }
    rows
}

/// What stands in quotes at the start of `rest`, the first quote gone, and how many bytes it and its
/// last quote take.
fn quoted(rest: &str) -> Option<(String, usize)> {
    let mut inside = String::new();
    let mut chars = rest.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c != '"' {
            inside.push(c);
        } else if chars.peek().is_some_and(|(_, next)| *next == '"') {
            chars.next();
            inside.push('"');
        } else {
            return Some((inside, at + 1));
        }
    }
    None
}

/// What a paste does, and what to say of it where it isn't plain.
#[derive(Debug, Clone, PartialEq)]
pub struct Pasted {
    pub edit: Edit,
    /// The cells it filled, to select.
    pub filled: Option<Selection>,
    pub said: Option<String>,
}

/// The most cells of a paste that can't be read are named.
const TOLD: usize = 3;

/// Reads each cell of a paste as one of its column, or says which of them can't be.
struct Reading<'n, 'm> {
    names: &'n Names<'m>,
    columns: &'n Columns,
    wrong: Vec<String>,
    more: usize,
}

impl Reading<'_, '_> {
    fn cell(&mut self, line: usize, column: usize, text: &str) -> Row {
        let of = &self.columns.columns[column];
        match read(&of.kind, text, self.names) {
            Ok(value) => value,
            Err(why) if self.wrong.len() < TOLD => {
                let at = if self.columns.is_list() { format!("line {}", line + 1) } else { format!("line {}, {}", line + 1, of.heading.text()) };
                self.wrong.push(format!("{at}: {why}"));
                None
            }
            Err(_) => {
                self.more += 1;
                None
            }
        }
    }

    fn done(self) -> Result<(), String> {
        if self.wrong.is_empty() {
            return Ok(());
        }
        let more = if self.more > 0 { format!("; and {} more cells", self.more) } else { String::new() };
        Err(format!("Nothing was pasted. {}{more}", crate::status::capitalised(&self.wrong.join("; "))))
    }
}

/// What pasting `cells` over `selection` does to a table's rows: they fill from its first cell on,
/// adding rows past the last, one alone fills every cell selected, and a first line that has the
/// columns' headings says which column each belongs to, its rows found by their entry.
pub fn paste(rows: &[Row], columns: &Columns, selection: Selection, cells: &[Vec<String>], names: &Names) -> Result<Pasted, String> {
    let list = columns.is_list();
    if cells.is_empty() {
        return Err("There is nothing to paste: copy cells in a spreadsheet first".into());
    }
    let mut reading = Reading { names, columns, wrong: Vec::new(), more: 0 };
    // One value over several cells fills them all.
    if let [line] = cells
        && let [one] = &line[..]
        && !selection.is_one()
    {
        let mut edit = Edit::default();
        for row in selection.rows().filter(|&row| row < rows.len()) {
            for column in selection.columns() {
                let value = reading.cell(0, column, one);
                edit.set.push((Cell { row, column }, value));
            }
        }
        reading.done()?;
        return Ok(Pasted { edit, filled: Some(selection), said: None });
    }
    if !list && let Some(places) = headed(&cells[0], columns) {
        return paste_by_heading(rows, columns, &places, &cells[1..], reading);
    }
    // A list's values may come in one line as well.
    let across: Vec<Vec<String>>;
    let cells = if list && cells.len() == 1 {
        across = cells[0].iter().map(|cell| vec![cell.clone()]).collect();
        &across
    } else {
        cells
    };
    let first = Cell { row: *selection.rows().start(), column: *selection.columns().start() };
    let width = cells.iter().map(Vec::len).max().unwrap_or(0);
    let room = columns.columns.len() - first.column.min(columns.columns.len());
    if width > room {
        return Err(if list {
            format!("Nothing was pasted: it is {width} columns wide, and a list has one value a line")
        } else {
            format!("Nothing was pasted: it is {width} columns wide, and there are {room} from the cell selected on. Select a cell further left, or add columns first")
        });
    }
    let mut edit = Edit::default();
    let mut added = Vec::new();
    for (line, given) in cells.iter().enumerate() {
        let row = first.row + line;
        let read: Vec<(usize, Row)> = given.iter().enumerate().map(|(at, text)| (first.column + at, reading.cell(line, first.column + at, text))).collect();
        if row < rows.len() {
            edit.set.extend(read.into_iter().map(|(column, value)| (Cell { row, column }, value)));
        } else if list {
            added.extend(read.into_iter().next().map(|(_, value)| value));
        } else {
            let mut its = vec![None; columns.columns.len()];
            read.into_iter().for_each(|(column, value)| its[column] = value);
            added.push(Some(OwnValue::List(its.into())));
        }
    }
    reading.done()?;
    let count = added.len();
    if count > 0 {
        edit.add = Some((rows.len(), added));
    }
    let last = Cell { row: first.row.min(rows.len()) + cells.len() - 1, column: first.column + width.max(1) - 1 };
    Ok(Pasted { edit, filled: Some(Selection { from: Cell { row: first.row.min(rows.len()), ..first }, to: last }), said: (count > 0 && rows.len() > first.row).then(|| format!("Added {}", count_words(count, list))) })
}

/// The column each cell of a paste's first line heads, if every one of them is a heading.
fn headed(line: &[String], columns: &Columns) -> Option<Vec<usize>> {
    let place = |cell: &String| columns.columns.iter().position(|column| column.heading.text().eq_ignore_ascii_case(cell.trim()) || own_name(column.heading.text()).eq_ignore_ascii_case(cell.trim()));
    let places: Vec<usize> = line.iter().map(place).collect::<Option<_>>()?;
    let once: HashSet<usize> = places.iter().copied().collect();
    (once.len() == places.len()).then_some(places)
}

fn paste_by_heading(rows: &[Row], columns: &Columns, places: &[usize], lines: &[Vec<String>], mut reading: Reading) -> Result<Pasted, String> {
    let index = columns.index();
    let key = |value: &OwnValue| copied(&Type::String, Some(value));
    let mut known: HashMap<String, usize> = HashMap::new();
    if let Some(column) = index.filter(|index| places.contains(index)) {
        known.extend((0..rows.len()).filter_map(|row| Some((key(cell(rows, false, Cell { row, column })?), row))));
    }
    let mut edit = Edit::default();
    let mut added: Vec<Row> = Vec::new();
    let mut changed = 0;
    for (line, given) in lines.iter().enumerate() {
        let read: Vec<(usize, Row)> = places.iter().zip(given).map(|(&column, text)| (column, reading.cell(line + 1, column, text))).collect();
        let entry = read.iter().find(|(column, _)| Some(*column) == index).and_then(|(_, value)| value.as_ref());
        match entry.and_then(|entry| known.get(&key(entry))) {
            Some(&row) => {
                changed += 1;
                edit.set.extend(read.into_iter().map(|(column, value)| (Cell { row, column }, value)));
            }
            None => {
                let mut its = vec![None; columns.columns.len()];
                read.into_iter().for_each(|(column, value)| its[column] = value);
                added.push(Some(OwnValue::List(its.into())));
            }
        }
    }
    reading.done()?;
    let count = added.len();
    if count > 0 {
        edit.add = Some((rows.len(), added));
    }
    let said = match (changed, count) {
        (0, 0) => return Err("Nothing was pasted: it has headings and no rows".into()),
        (0, count) => format!("Added {} by the headings", count_words(count, false)),
        (changed, 0) => format!("Changed {} by their entries", count_words(changed, false)),
        (changed, count) => format!("Changed {} by their entries and added {count}", count_words(changed, false)),
    };
    Ok(Pasted { edit, filled: None, said: Some(said) })
}

/// Columns and rows made from a paste into a table that has none.
#[derive(Debug, Clone, PartialEq)]
pub struct MadeOf {
    pub columns: Columns,
    pub rows: Rows,
    pub said: String,
}

/// Makes a table of what a spreadsheet copied: its first line heads the columns, unless it has
/// numbers in it, a heading that names an object or a class standing for it, and each column has the
/// type its cells fit.
pub fn made_of(cells: &[Vec<String>], names: &Names) -> Result<MadeOf, String> {
    let width = cells.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return Err("There is nothing to paste: copy cells in a spreadsheet first".into());
    }
    let is_figure = |cell: &str| read(&Type::Float, cell, names).is_ok_and(|value| value.is_some()) || read(&Type::Time, cell, names).is_ok_and(|value| value.is_some());
    let heads = cells.len() > 1 && !cells[0].iter().skip(1).any(|cell| is_figure(cell)) && cells[0].iter().any(|cell| !cell.trim().is_empty());
    let lines = if heads { &cells[1..] } else { cells };
    let mut columns: Vec<TableColumn> = Vec::new();
    for at in 0..width {
        let text = if heads { cells[0].get(at).map_or("", |cell| cell.trim()) } else { "" };
        let mut heading = heading_of(text, None, names);
        let given: Vec<&str> = lines.iter().filter_map(|line| line.get(at)).map(|cell| cell.trim()).filter(|cell| !cell.is_empty()).collect();
        let kind = type_of(&given, !matches!(heading, Heading::Name(_)), names);
        if text.is_empty() {
            heading = Heading::Name(match (&kind, at) {
                (Type::Class(_), 0) => "MU class".to_string(),
                (Type::Object(_), 0) => "Object".to_string(),
                _ => format!("Column {}", at + 1),
            });
        }
        if columns.iter().any(|column| column.heading.text() == heading.text()) {
            return Err(format!("Nothing was pasted: two columns are headed `{}`, and a column is found by its heading", heading.text()));
        }
        columns.push(TableColumn { heading, kind, inner: None });
    }
    // Rows are found by the first column where its entries can be.
    let firsts: Vec<&str> = lines.iter().filter_map(|line| line.first()).map(|cell| cell.trim()).filter(|cell| !cell.is_empty()).collect();
    let once: HashSet<&str> = firsts.iter().copied().collect();
    let row_index = (once.len() != firsts.len()).then(|| crabsim_model::tables::NO_INDEX.to_string());
    let columns = Columns { columns: columns.into(), row_index };
    let mut reading = Reading { names, columns: &columns, wrong: Vec::new(), more: 0 };
    let rows: Rows = lines
        .iter()
        .enumerate()
        .map(|(line, given)| Some(OwnValue::List((0..width).map(|at| given.get(at).and_then(|text| reading.cell(line + usize::from(heads), at, text))).collect())))
        .collect();
    reading.done()?;
    let types: Vec<String> = columns.columns.iter().take(4).map(|column| format!("{} is {}", column.heading.text(), crabsim_model::types::with_article(&column.kind))).collect();
    let more = if columns.columns.len() > 4 { ", \u{2026}" } else { "" };
    let mut said = format!("Made {} column{} and {}: {}{more}. Change columns sets others", width, if width == 1 { "" } else { "s" }, count_words(rows.len(), false), types.join(", "));
    if columns.row_index.is_some() {
        said += ". The first column has an entry twice, so rows are found by their number only";
    }
    Ok(MadeOf { columns, rows, said })
}

/// What a column is headed by where `text` was typed: the object or class of that name, or a name.
/// One that was a plain name, `was`, stays one.
pub fn heading_of(text: &str, was: Option<&Heading>, names: &Names) -> Heading {
    let text = text.trim();
    if let Some(was) = was.filter(|was| was.text() == text) {
        return was.clone();
    }
    if let Some(name) = names.find(&Type::Object(None), text) {
        return Heading::Object(name);
    }
    // A class of objects or MUs of the model's own: `Station` is more likely a word.
    if let Some(name) = names.find(&Type::Class(None), text).filter(|name| !BUILT_IN_CLASSES.contains(&name.as_str())) {
        return Heading::Class(name);
    }
    Heading::Name(text.to_string())
}

/// The type a pasted column's cells fit: numbers under an object or a class are times in seconds,
/// as a cycle time is.
fn type_of(cells: &[&str], under_object: bool, names: &Names) -> Type {
    let all = |kind: &Type| !cells.is_empty() && cells.iter().all(|cell| read(kind, cell, names).is_ok());
    let number = all(&Type::Float);
    if cells.is_empty() || number && under_object {
        return if under_object { Type::Time } else { Type::String };
    }
    if number {
        return if all(&Type::Int) { Type::Int } else { Type::Float };
    }
    let mu_class = Type::Class(Some(BUILT_IN_MU_CLASS.to_string()));
    if cells.iter().all(|cell| cell.ends_with('%')) && all(&Type::Share) {
        return Type::Share;
    }
    let found = [Type::Bool, mu_class, Type::Object(None), Type::Time].into_iter().find(|kind| all(kind));
    let of_enum = || names.model.enums.iter().map(|own| Type::Enum(own.name.clone())).find(|kind| all(kind));
    found.or_else(of_enum).unwrap_or(Type::String)
}

// ---------- Changing a table ----------

/// Columns as a model file writes them.
pub fn columns_json(columns: &[TableColumn]) -> Value {
    let column = |column: &TableColumn| {
        let mut fields = json!({ column.heading.key(): column.heading.text(), "type": column.kind.to_string() });
        if let Some(inner) = &column.inner {
            fields["columns"] = columns_json(&inner.columns);
            if let Some(index) = &inner.row_index {
                fields["row_index"] = json!(index);
            }
        }
        fields
    };
    Value::Array(columns.iter().map(column).collect())
}

/// Something to change about a table or list of the model, by its name as [`Model::open_table`]
/// takes it. Each is one step of undo.
#[derive(Debug, Clone, PartialEq)]
pub enum TableChange {
    /// Its rows by hand, one edit after the other. `by_entry` has the rows an edit was made on where
    /// those were a run's, which may lie elsewhere than the model's: each row is found by its entry,
    /// and one the model doesn't have is left out.
    Rows { table: String, edits: Vec<Edit>, by_entry: Option<Seen> },
    /// Every row anew.
    Replace { table: String, rows: Rows },
    /// Other columns, with where each stood before, and the rows as those columns have them where the
    /// table has rows of its own.
    Columns { table: String, columns: Columns, from: Vec<Option<usize>>, rows: Option<Rows> },
    /// The type of a list's values, with those it has of its own.
    ValueType { table: String, kind: Type, rows: Option<Rows> },
    /// A CSV file's rows in place of its own, with the columns made of it where the table had none.
    /// The table remembers the file.
    Read { table: String, columns: Option<Columns>, rows: Rows, file: String },
    /// The CSV file a table was written to, which it remembers.
    File { table: String, file: String },
    /// What code made of these tables, where they keep it.
    Keep { tables: Vec<(String, Rows)> },
}

impl TableChange {
    /// What it does, for an error or a question.
    pub fn what(&self) -> String {
        match self {
            TableChange::Rows { table, .. } | TableChange::Replace { table, .. } => format!("Changing {table}"),
            TableChange::Columns { table, .. } => format!("Changing the columns of {table}"),
            TableChange::ValueType { table, .. } => format!("Changing the type of {table}"),
            TableChange::Read { table, file, .. } => format!("Reading {file} into {table}"),
            TableChange::File { table, file } => format!("Remembering {file} for {table}"),
            TableChange::Keep { tables } => match &tables[..] {
                [(table, _)] => format!("Keeping what the run wrote to {table}"),
                tables => format!("Keeping what the run wrote to {} tables", tables.len()),
            },
        }
    }
}

/// What carrying a table's rows over to other columns costs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Carried {
    pub rows: Vec<Row>,
    /// Cells that aren't of their column's new type, now empty.
    pub emptied: usize,
}

/// Rows of the columns `before` as rows of the columns `after`, `from` saying which each was: a cell
/// of another type is read as one of it where it can be.
pub fn carry(rows: &[Row], before: &Columns, after: &Columns, from: &[Option<usize>], names: &Names) -> Carried {
    let mut carried = Carried::default();
    let same = |at: usize| from[at].and_then(|was| before.columns.get(was)).is_some_and(|was| was.kind == after.columns[at].kind && was.inner == after.columns[at].inner);
    let same: Vec<bool> = (0..after.columns.len()).map(same).collect();
    for row in rows {
        let Some(OwnValue::List(cells)) = row else {
            carried.rows.push(row.clone());
            continue;
        };
        let cell = |at: usize| {
            let was = from[at]?;
            let value = cells.get(was)?.as_ref()?;
            if same[at] {
                return Some((Some(value.clone()), 0));
            }
            Some(converted(value, &before.columns[was], &after.columns[at], names))
        };
        let mut its = Vec::with_capacity(after.columns.len());
        for at in 0..after.columns.len() {
            let (value, emptied) = cell(at).unwrap_or_default();
            carried.emptied += emptied;
            its.push(value);
        }
        carried.rows.push(Some(OwnValue::List(its.into())));
    }
    carried
}

/// A cell as one of another column, and how many values were lost with it.
fn converted(value: &OwnValue, before: &TableColumn, after: &TableColumn, names: &Names) -> (Row, usize) {
    match (value, &before.kind, &after.kind) {
        // A table in a cell keeps its rows by the headings of its columns.
        (OwnValue::List(rows), Type::Table, Type::Table) => {
            let (was, is) = (before.inner.as_deref().cloned().unwrap_or_default(), after.inner.as_deref().cloned().unwrap_or_default());
            let from: Vec<Option<usize>> = kept_columns(&was, &is);
            let carried = carry(rows, &was, &is, &from, names);
            (Some(OwnValue::List(carried.rows.into())), carried.emptied)
        }
        (OwnValue::List(values), Type::List(from), Type::List(to)) => {
            let (values, emptied) = values_as(values, from, to, names);
            (Some(OwnValue::List(values)), emptied)
        }
        (OwnValue::List(rows), ..) => (None, usize::from(!rows.is_empty())),
        (value, from, to) => match as_type(value, from, to, names) {
            Some(value) => (Some(value), 0),
            None => (None, 1),
        },
    }
}

/// A list's values as ones of another type, and how many can't be, now empty.
pub fn values_as(rows: &[Row], from: &Type, to: &Type, names: &Names) -> (Rows, usize) {
    let mut emptied = 0;
    let values = rows.iter().map(|value| {
        let value = value.as_ref()?;
        let read = as_type(value, from, to, names);
        emptied += usize::from(read.is_none());
        read
    });
    let values: Rows = values.collect();
    (values, emptied)
}

fn as_type(value: &OwnValue, from: &Type, to: &Type, names: &Names) -> Option<OwnValue> {
    if from == to {
        return Some(value.clone());
    }
    let text = match (value, to) {
        // A time as the number of its seconds, which it is typed as.
        (OwnValue::Time(time), Type::Int | Type::Float) => value_types::number(time.as_millis() as f64 / 1000.0),
        (value, _) => copied(from, Some(value)),
    };
    read(to, &text, names).ok().flatten()
}

/// The place each column of `after` had in `before`, by its heading, or the one renamed in its place.
pub fn kept_columns(before: &Columns, after: &Columns) -> Vec<Option<usize>> {
    let place = |heading: &Heading, among: &Columns| among.columns.iter().position(|column| column.heading.text() == heading.text());
    after
        .columns
        .iter()
        .enumerate()
        .map(|(at, column)| place(&column.heading, before).or_else(|| before.columns.get(at).filter(|gone| place(&gone.heading, after).is_none()).map(|_| at)))
        .collect()
}

/// The name of the table in the cell of `table` at `at`, as [`Model::open_table`] finds it: by its
/// column's heading and its row's entry, or by their places.
pub fn name_inside(name: &str, table: &Opened, rows: &[Row], at: Cell) -> String {
    let fine = |text: &str| !text.is_empty() && !text.contains([',', '[', ']']) && !text.starts_with('#') && text.trim() == text;
    let entry = table
        .columns
        .index()
        .filter(|_| !table.is_list())
        .and_then(|column| cell(rows, false, Cell { row: at.row, column }).filter(|entry| first_with(rows, Some(column), entry) == Some(at.row)))
        .map(|entry| entry.written())
        .filter(|text| fine(text) && !matches!(text.as_str(), "this" | "mu.class"));
    let row = entry.unwrap_or_else(|| format!("#{}", at.row + 1));
    if table.is_list() {
        return format!("{name}[{row}]");
    }
    let heading = table.columns.columns[at.column].heading.text();
    let column = if fine(heading) { heading.to_string() } else { format!("#{}", at.column + 1) };
    format!("{name}[{column}, {row}]")
}

/// Whether a class or object is a Table or List, by its built-in class.
pub fn is_table_window(built_in: &str) -> bool {
    is_table(built_in)
}
