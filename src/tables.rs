//! Tables in a run (ADR 0044, spec issue 403 T9): rows of typed columns that lines and code read by
//! column and row, and code changes. A list is a table of one column whose rows go by number.
//!
//! Reading a cell is what everything here is laid out for, since an MU may do it at every Station:
//!
//! - **A cell is a number,** as every value in a run is (`crate::attributes`), `NAN` being an empty
//!   one. A cell of type `Table` holds a `TableId`, a class a `ClassId`.
//! - **Cells lie by column,** one column after another in one allocation, so a whole column is a
//!   slice and a cell's place is one multiplication.
//! - **A name in a lookup is a place before the run** (`Lookup`). A row found by an object, a class,
//!   a text or a whole number is one read of an array, whatever the number of rows (`Keys`): a text
//!   is the place of a text by then. Only entries spread far apart, or not whole, are hashed.
//! - **An MU's class is one read too:** the row of its class, or of the nearest class above it that
//!   has one, is worked out for every MU kind as the run is built, and again when code changes the
//!   rows of such a table (`ClassTree::nearest`).
//! - **A table is shared until something changes it** (`Arc::make_mut`): between runs of one model,
//!   a run and its checkpoints, and a run and the states it reports. A run that only reads holds no
//!   copy at all.
//!
//! The tables of a run stand beside its objects, in what only runs with some carry (`Tables`), so a
//! model without tables pays nothing for them. The table objects themselves (`TableObject`) are
//! only there to keep ids, and take part in nothing.

use crate::attributes::{AttributeId, SetTo, Texts};
use crate::error::RunError;
use crate::files::{CsvWrites, TableCsv};
use crate::flows::{MoveableUnit, MuKindId};
use crate::hooks::Refusal;
use crate::orders::{OrderProgress, Orders, SourceOrders};
use crate::rules::MuFacts;
use crate::search::{self, ColumnBy, ColumnFigure, Search, SortBy, Term};
use crate::time::SimTime;
use crate::types::Type;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// A table of a run, by its place among the model's tables: those that are objects, those an
/// object's own attribute holds and those in cells of others.
pub type TableId = u32;

/// A class of the model, by its place in the model's `ClassTree`.
pub type ClassId = u32;

/// A lookup the model's lines make, by its place in the model's list of them.
pub type LookupId = u32;

/// How many rows a table may have before code appending one more ends the run, unless it is given
/// another limit.
pub const ROW_LIMIT: u32 = 100_000;

/// An empty cell.
pub const EMPTY: f64 = f64::NAN;

/// No place: rows and columns are counted in `u32`s, and none is ever this many.
const NOWHERE: u32 = u32::MAX;

fn somewhere(place: u32) -> Option<u32> {
    (place != NOWHERE).then_some(place)
}

// ---------- Classes ----------

/// The model's classes as tables need them: which is derived from which, and which each MU kind and
/// each object is of. A run knows classes only by these numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassTree {
    /// By `ClassId`.
    pub names: Vec<String>,
    /// By `ClassId`: the class it is derived from.
    pub parents: Vec<Option<ClassId>>,
    /// By `MuKindId`: the MU class whose MUs these are.
    pub mu_kinds: Vec<ClassId>,
    /// By object id: its class. Empty where nothing needs it, and then no object is refused for
    /// its class.
    pub objects: Vec<ClassId>,
}

impl ClassTree {
    pub fn named(&self, name: &str) -> Option<ClassId> {
        self.names.iter().position(|own| own == name).map(|at| at as ClassId)
    }

    pub fn name(&self, class: ClassId) -> Option<&str> {
        self.names.get(class as usize).map(String::as_str)
    }

    pub fn of_mu_kind(&self, kind: MuKindId) -> Option<ClassId> {
        self.mu_kinds.get(usize::from(kind)).copied()
    }

    /// The class itself, then the one it is derived from, and so on up.
    fn upwards(&self, class: ClassId) -> impl Iterator<Item = ClassId> + '_ {
        // A tree has no circle; were there one, it ends after as many steps as there are classes.
        std::iter::successors(Some(class), |&class| self.parents.get(class as usize).copied().flatten()).take(self.names.len() + 1)
    }

    /// Whether the class is `of` or derived from it.
    pub fn is_a(&self, class: ClassId, of: ClassId) -> bool {
        self.upwards(class).any(|above| above == of)
    }

    /// Where each class, and after them each MU kind, is found: its own place, or that of the
    /// nearest class above it that has one.
    fn nearest(&self, own: impl Fn(ClassId) -> Option<u32>) -> Vec<u32> {
        let mut nearest: Vec<u32> = (0..self.names.len() as ClassId).map(|class| self.upwards(class).find_map(&own).unwrap_or(NOWHERE)).collect();
        nearest.extend(self.mu_kinds.iter().map(|&class| self.upwards(class).find_map(&own).unwrap_or(NOWHERE)));
        nearest
    }

    /// Where `nearest` keeps an MU kind's place.
    #[inline]
    fn at_mu_kind(&self, kind: MuKindId) -> usize {
        self.names.len() + usize::from(kind)
    }
}

// ---------- Keys ----------

/// How a row or a heading is found by a number: read from an array where the numbers are whole and
/// lie close together, as objects', classes', texts' and most orders' do, and hashed otherwise.
#[derive(Debug, Clone)]
enum Keys {
    Array { first: f64, places: Vec<u32> },
    Hashed(HashMap<u64, u32, BuildHasherDefault<KeyHasher>>),
}

/// Hashes a number's bits by one multiplication, both halves of the product folded together, since
/// whole numbers differ in their upper bits only. Nobody chooses a run's numbers to collide.
#[derive(Debug, Default, Clone, Copy)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }
    #[inline]
    fn write_u64(&mut self, bits: u64) {
        let product = u128::from(self.0 ^ bits) * 0x9E37_79B9_7F4A_7C15_u128;
        self.0 = product as u64 ^ (product >> 64) as u64;
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// A number's bits, 0 and -0 being one number.
#[inline]
fn bits(key: f64) -> u64 {
    (key + 0.0).to_bits()
}

impl Keys {
    /// Room in an array for numbers this many times as many as the entries, and `SPARE` more.
    const SPREAD: f64 = 8.0;
    const SPARE: f64 = 1_024.0;

    /// The entries' places, empty entries left out, with room above the largest for as many again
    /// if `growing`. Of two alike the later counts: whoever builds a table refuses those first.
    fn new(entries: impl Iterator<Item = (f64, u32)> + Clone, growing: bool) -> Keys {
        let (mut count, mut least, mut most, mut whole) = (0.0, f64::INFINITY, f64::NEG_INFINITY, true);
        for (key, _) in entries.clone().filter(|(key, _)| !key.is_nan()) {
            count += 1.0;
            least = least.min(key);
            most = most.max(key);
            whole &= key.fract() == 0.0;
        }
        if count == 0.0 {
            return Keys::Array { first: 0.0, places: Vec::new() };
        }
        let range = most - least + 1.0;
        // Beyond 2^53 a number and the next are the same to an `f64`.
        if whole && range <= count * Keys::SPREAD + Keys::SPARE && least.abs().max(most.abs()) < 9.0e15 {
            let room = if growing { range + range.max(256.0) } else { range };
            let mut places = vec![NOWHERE; room as usize];
            for (key, place) in entries.filter(|(key, _)| !key.is_nan()) {
                places[(key - least) as usize] = place;
            }
            return Keys::Array { first: least, places };
        }
        Keys::Hashed(entries.filter(|(key, _)| !key.is_nan()).map(|(key, place)| (bits(key), place)).collect())
    }

    #[inline]
    fn find(&self, key: f64) -> Option<u32> {
        match self {
            Keys::Array { first, places } => {
                let from_first = key - first;
                // A number below 0, or none, becomes 0, and one past the end the last there is:
                // neither is then the number it came from, or in the array.
                let at = from_first as usize;
                if at as f64 != from_first {
                    return None;
                }
                places.get(at).copied().and_then(somewhere)
            }
            Keys::Hashed(places) => places.get(&bits(key)).copied(),
        }
    }

    /// Puts the entry at this place, or says that it has no room for it, and has to be made again.
    fn set(&mut self, key: f64, place: u32) -> bool {
        match self {
            Keys::Array { first, places } => {
                let from_first = key - *first;
                let at = from_first as usize;
                match places.get_mut(at) {
                    Some(slot) if at as f64 == from_first => *slot = place,
                    _ => return false,
                }
            }
            Keys::Hashed(places) => {
                places.insert(bits(key), place);
            }
        }
        true
    }

    fn remove(&mut self, key: f64) {
        match self {
            Keys::Array { .. } => {
                if self.find(key).is_some() {
                    self.set(key, NOWHERE);
                }
            }
            Keys::Hashed(places) => {
                places.remove(&bits(key));
            }
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Keys::Array { places, .. } => places.len() * 4,
            Keys::Hashed(places) => places.capacity() * 17,
        }
    }
}

// ---------- Columns ----------

/// What a column is found by, beside its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    /// Its label, or nothing but its number if that is empty.
    Name,
    Object(u32),
    /// A class, and every class derived from it without a column of its own.
    Class(ClassId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub heading: Heading,
    /// Its heading as it is written, an object's or a class's name for one of those.
    pub label: String,
    pub ty: Type,
    /// For an enum, the values its words have, which its cells may take: any text's if empty.
    pub words: Vec<f64>,
}

impl Column {
    pub fn named(label: impl Into<String>, ty: Type) -> Column {
        Column { heading: Heading::Name, label: label.into(), ty, words: Vec::new() }
    }

    pub fn of_object(object: u32, label: impl Into<String>, ty: Type) -> Column {
        Column { heading: Heading::Object(object), label: label.into(), ty, words: Vec::new() }
    }

    pub fn of_class(class: ClassId, label: impl Into<String>, ty: Type) -> Column {
        Column { heading: Heading::Class(class), label: label.into(), ty, words: Vec::new() }
    }
}

/// A table's columns, and which one's entries find a row: what never changes during a run.
#[derive(Debug)]
pub struct Shape {
    columns: Vec<Column>,
    row_index: Option<u32>,
    /// Whether the row index's entries are classes, so a row stands for those derived from it.
    class_rows: bool,
    by_label: HashMap<String, u32>,
    by_object: Keys,
    /// By class, and after them by MU kind (`ClassTree::nearest`).
    by_class: Vec<u32>,
    /// By column, for `Object<Class>` and `Class<Class>`: that class.
    of_class: Vec<Option<ClassId>>,
    classes: Arc<ClassTree>,
}

impl Shape {
    /// Columns in order, and which one's entries find a row, by its place, if any. Refused with
    /// every problem found.
    pub fn new(columns: Vec<Column>, row_index: Option<u32>, classes: Arc<ClassTree>) -> Result<Arc<Shape>, Vec<TableProblem>> {
        let mut problems = Vec::new();
        for (at, column) in columns.iter().enumerate() {
            let same = |other: &Column| match (other.heading, column.heading) {
                (Heading::Name, Heading::Name) => !column.label.is_empty() && other.label == column.label,
                (one, two) => one == two,
            };
            if let Some(first) = columns[..at].iter().position(same) {
                problems.push(TableProblem::SameHeading { first: first as u32, second: at as u32 });
            }
        }
        if let Some(column) = row_index.filter(|&at| at as usize >= columns.len()) {
            problems.push(TableProblem::NoIndexColumn { column });
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let places = || columns.iter().zip(0u32..);
        let by_label = places().filter(|(column, _)| !column.label.is_empty()).map(|(column, at)| (column.label.clone(), at)).collect();
        let by_object = Keys::new(places().filter_map(|(column, at)| if let Heading::Object(object) = column.heading { Some((f64::from(object), at)) } else { None }), false);
        let by_class = classes.nearest(|class| places().find(|(column, _)| column.heading == Heading::Class(class)).map(|(_, at)| at));
        let of_class = columns
            .iter()
            .map(|column| match &column.ty {
                Type::Object(Some(class)) | Type::Class(Some(class)) => classes.named(class),
                _ => None,
            })
            .collect();
        let class_rows = row_index.is_some_and(|at| matches!(columns[at as usize].ty, Type::Class(_)));
        Ok(Arc::new(Shape { row_index, class_rows, by_label, by_object, by_class, of_class, classes, columns }))
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The column whose entries find a row, if any.
    pub fn row_index(&self) -> Option<u32> {
        self.row_index
    }

    pub fn classes(&self) -> &Arc<ClassTree> {
        &self.classes
    }

    /// The column of this label, whatever its heading is.
    pub fn column_named(&self, label: &str) -> Option<u32> {
        self.by_label.get(label).copied()
    }

    pub fn column_of_object(&self, object: u32) -> Option<u32> {
        self.by_object.find(f64::from(object))
    }

    /// The column of the class, or of the nearest class above it that has one.
    pub fn column_of_class(&self, class: ClassId) -> Option<u32> {
        self.by_class.get(class as usize).copied().and_then(somewhere).filter(|_| (class as usize) < self.classes.names.len())
    }

    /// The column of an MU's class, or of the nearest class above it that has one.
    #[inline]
    pub fn column_of_mu(&self, kind: MuKindId) -> Option<u32> {
        self.by_class.get(self.classes.at_mu_kind(kind)).copied().and_then(somewhere)
    }

    /// The columns whose cells are tables themselves, lists included.
    fn inner(&self) -> impl Iterator<Item = u32> + '_ {
        self.columns.iter().zip(0u32..).filter(|(column, _)| matches!(column.ty, Type::Table | Type::List(_))).map(|(_, at)| at)
    }

    /// What is wrong with this value in this column, if it doesn't fit its type. An empty cell fits
    /// any. `objects` is how many objects the model has.
    fn unfit(&self, column: u32, value: f64, texts: Option<&Texts>, objects: u32) -> Option<String> {
        if value.is_nan() {
            return None;
        }
        let Column { ty, label, words, .. } = &self.columns[column as usize];
        let whole = |limit: usize| value.fract() == 0.0 && value >= 0.0 && value < limit as f64;
        let of_class = |class: Option<&ClassId>| match (self.of_class[column as usize], class) {
            (Some(of), Some(&class)) => self.classes.is_a(class, of),
            _ => true,
        };
        let fits = value.is_finite()
            && match ty {
                Type::Int => value.fract() == 0.0,
                Type::Bool => value == 0.0 || value == 1.0,
                Type::Time => value.fract() == 0.0 && value >= 0.0,
                Type::String => texts.is_some_and(|texts| texts.text(value).is_some()),
                Type::Enum(_) => if words.is_empty() { texts.is_some_and(|texts| texts.text(value).is_some()) } else { words.contains(&value) },
                Type::Object(_) => whole(objects as usize) && of_class(self.classes.objects.get(value as usize)),
                Type::Class(_) => whole(self.classes.names.len()) && of_class(Some(&(value as ClassId))),
                Type::Float | Type::Length | Type::Speed | Type::Share | Type::Angle | Type::Function | Type::List(_) | Type::Table => true,
            };
        (!fits).then(|| format!("{} is no {ty}, which column \"{label}\" holds", self.sought(column, value, texts)))
    }

    /// A value of this column in words.
    fn sought(&self, column: u32, value: f64, texts: Option<&Texts>) -> Sought {
        let name = |text: Option<&str>| text.map(|text| Sought::Name(text.to_string()));
        match self.columns[column as usize].ty {
            Type::String | Type::Enum(_) => name(texts.and_then(|texts| texts.text(value))),
            Type::Object(_) if value >= 0.0 => Some(Sought::Object(value as u32)),
            Type::Class(_) if value >= 0.0 => self.classes.name(value as ClassId).map(|name| Sought::Class(name.to_string())),
            Type::Time if value >= 0.0 => Some(Sought::Time(SimTime::from_millis(value as u64))),
            _ => None,
        }
        .unwrap_or(Sought::Value(value))
    }
}

/// Why something asked of a table isn't done: nothing has changed then (ADR 0047).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableError {
    pub kind: TableErrorKind,
    pub reason: String,
}

/// What a `TableError` is about, for code to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableErrorKind {
    NoColumn,
    NoRow,
    /// A value that its column's type doesn't have, or that can't be compared with it.
    WrongType,
    /// An entry that another row has in the row index.
    TakenEntry,
    /// A file that isn't there (ADR 0047).
    NoFile,
    /// A file that can't be read into the table: `reason` names the line.
    BadFile,
    /// A file code may not use, such as one outside the models folder.
    NotAllowed,
    /// Anything else, as only `reason` says.
    Other,
}

impl TableError {
    pub(crate) fn new(kind: TableErrorKind, reason: impl Into<String>) -> TableError {
        TableError { kind, reason: reason.into() }
    }

    pub(crate) fn other(reason: impl Into<String>) -> TableError {
        TableError::new(TableErrorKind::Other, reason)
    }
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for TableError {}

impl From<TableError> for Refusal {
    fn from(error: TableError) -> Refusal {
        Refusal(error.reason)
    }
}

impl From<Refusal> for TableError {
    fn from(refusal: Refusal) -> TableError {
        TableError::other(refusal.0)
    }
}

/// Why columns or rows make no table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableProblem {
    /// Two columns, by their places, have one heading.
    SameHeading { first: u32, second: u32 },
    /// The row index names a column the table doesn't have.
    NoIndexColumn { column: u32 },
    /// The cells don't fill whole rows of the table's columns.
    UnevenRows { cells: usize, columns: usize },
    /// Two rows, by their places, have one entry in the row index.
    SameEntry { first: u32, second: u32 },
    /// A cell holds an infinite number.
    NoNumber { column: u32, row: u32 },
}

// ---------- Rows ----------

/// A table's rows, with its columns. Rows and columns are counted from 0 here; what a user reads
/// counts them from 1.
///
/// Each column has the same room, and its rows lie in it from `first` on, so deleting the first row
/// moves nothing, and appending rarely does: a table used as a queue costs the same whatever its
/// length.
#[derive(Debug, Clone)]
pub struct Contents {
    shape: Arc<Shape>,
    /// Column by column, `room` cells each.
    cells: Vec<f64>,
    room: u32,
    first: u32,
    rows: u32,
    /// Where in its column each entry of the row index stands, if there is one.
    keys: Keys,
    /// With classes for entries, where each class's row stands, and after them each MU kind's.
    nearest: Vec<u32>,
}

impl PartialEq for Contents {
    /// The same cells under the same columns, whatever room they lie in.
    fn eq(&self, other: &Contents) -> bool {
        let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| a == b || (a.is_nan() && b.is_nan()));
        self.rows == other.rows
            && (Arc::ptr_eq(&self.shape, &other.shape) || (self.shape.columns == other.shape.columns && self.shape.row_index == other.shape.row_index))
            && (0..self.columns()).all(|column| same(self.column(column), other.column(column)))
    }
}

impl Contents {
    /// These cells, row by row, `EMPTY` for an empty one. Refused with every problem found.
    pub fn new(shape: Arc<Shape>, cells: &[f64]) -> Result<Contents, Vec<TableProblem>> {
        let columns = shape.columns.len();
        if !cells.len().is_multiple_of(columns) {
            return Err(vec![TableProblem::UnevenRows { cells: cells.len(), columns }]);
        }
        let rows = cells.len().checked_div(columns).unwrap_or(0);
        let mut problems = Vec::new();
        for (at, _) in cells.iter().enumerate().filter(|(_, cell)| cell.is_infinite()) {
            problems.push(TableProblem::NoNumber { column: (at % columns) as u32, row: (at / columns) as u32 });
        }
        if let Some(index) = shape.row_index {
            let mut first_with: HashMap<u64, u32> = HashMap::with_capacity(rows);
            for (row, cells) in cells.chunks_exact(columns).enumerate() {
                let entry = cells[index as usize];
                if entry.is_nan() {
                    continue;
                }
                match first_with.entry(bits(entry)) {
                    std::collections::hash_map::Entry::Occupied(first) => problems.push(TableProblem::SameEntry { first: *first.get(), second: row as u32 }),
                    std::collections::hash_map::Entry::Vacant(free) => {
                        free.insert(row as u32);
                    }
                }
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let by_column = (0..columns).flat_map(|column| cells.iter().skip(column).step_by(columns)).copied().collect();
        let mut contents = Contents { shape, cells: by_column, room: rows as u32, first: 0, rows: rows as u32, keys: Keys::new(std::iter::empty(), false), nearest: Vec::new() };
        contents.find_keys(false);
        Ok(contents)
    }

    /// No rows.
    pub fn none(shape: Arc<Shape>) -> Contents {
        Contents::new(shape, &[]).expect("no rows are no problem")
    }

    pub fn shape(&self) -> &Arc<Shape> {
        &self.shape
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    pub fn columns(&self) -> u32 {
        self.shape.columns.len() as u32
    }

    /// A cell, `None` where it is empty or there is none.
    #[inline]
    pub fn cell(&self, column: u32, row: u32) -> Option<f64> {
        if column >= self.columns() || row >= self.rows {
            return None;
        }
        self.at(column, self.first + row)
    }

    /// A whole column, `EMPTY` where a cell is.
    pub fn column(&self, column: u32) -> &[f64] {
        let from = column as usize * self.room as usize + self.first as usize;
        &self.cells[from..from + self.rows as usize]
    }

    /// The tables in its cells, by their ids as cells hold them.
    fn inner_tables(&self) -> impl Iterator<Item = f64> + '_ {
        self.shape.inner().flat_map(|column| self.column(column)).copied().filter(|inner| !inner.is_nan())
    }

    /// A whole row, `EMPTY` where a cell is.
    pub fn row(&self, row: u32) -> impl Iterator<Item = f64> + '_ {
        assert!(row < self.rows, "the table has {} rows, not row {row}", self.rows);
        self.cells.iter().skip((self.first + row) as usize).step_by((self.room as usize).max(1)).copied()
    }

    /// The row this entry of the row index finds: for a class, its own or the nearest above it.
    pub fn row_of(&self, entry: f64) -> Option<u32> {
        self.stands(entry).map(|place| place - self.first)
    }

    /// The row with exactly this entry in the row index.
    pub fn row_with(&self, entry: f64) -> Option<u32> {
        self.keys.find(entry).map(|place| place - self.first)
    }

    /// The row of an MU's class, or of the nearest class above it that has one.
    pub fn row_of_mu(&self, kind: MuKindId) -> Option<u32> {
        self.stands_for(kind).map(|place| place - self.first)
    }

    /// The cell at this place in its column's room.
    #[inline]
    fn at(&self, column: u32, place: u32) -> Option<f64> {
        let value = self.cells[column as usize * self.room as usize + place as usize];
        (!value.is_nan()).then_some(value)
    }

    /// Where in its column's room the row an entry finds stands.
    #[inline]
    fn stands(&self, entry: f64) -> Option<u32> {
        if self.shape.class_rows {
            let class = entry as usize;
            return if class as f64 == entry && class < self.shape.classes.names.len() { somewhere(self.nearest[class]) } else { None };
        }
        self.keys.find(entry)
    }

    /// The same for an MU's class.
    #[inline]
    fn stands_for(&self, kind: MuKindId) -> Option<u32> {
        self.nearest.get(self.shape.classes.at_mu_kind(kind)).copied().and_then(somewhere)
    }

    /// Works out afresh where every entry stands.
    fn find_keys(&mut self, growing: bool) {
        if let Some(index) = self.shape.row_index {
            self.keys = Keys::new(self.column(index).iter().copied().zip(self.first..), growing);
            self.find_classes();
        }
    }

    fn find_classes(&mut self) {
        if self.shape.class_rows {
            self.nearest = self.shape.classes.nearest(|class| self.keys.find(f64::from(class)));
        }
    }

    /// Gives each column room for this many more rows: by moving the rows to its start where half of
    /// it is free there, and otherwise by doubling it. So a row appended costs the same on average,
    /// whatever the number of rows.
    fn make_room(&mut self, more: u32) {
        let (old, from, rows, more) = (self.room as usize, self.first as usize, self.rows as usize, more as usize);
        if from > rows && rows + more <= old {
            for column in 0..self.shape.columns.len() {
                self.cells.copy_within(column * old + from..column * old + from + rows, column * old);
            }
        } else {
            let room = (rows * 2).max(rows + more).max(8);
            let mut cells = vec![EMPTY; room * self.shape.columns.len()];
            for column in 0..self.shape.columns.len() {
                cells[column * room..column * room + rows].copy_from_slice(&self.cells[column * old + from..column * old + from + rows]);
            }
            self.cells = cells;
            self.room = room as u32;
        }
        self.first = 0;
        self.find_keys(true);
    }

    fn put(&mut self, column: u32, place: u32, value: f64) {
        // -0 is 0, so that equal cells have equal bits.
        self.cells[column as usize * self.room as usize + place as usize] = value + 0.0;
    }

    /// Sets a cell of a row there is, its value fitting and, in the row index, no other row's.
    fn set(&mut self, column: u32, row: u32, value: f64) {
        let place = self.first + row;
        let before = self.at(column, place);
        self.put(column, place, value);
        if self.shape.row_index == Some(column) {
            if let Some(before) = before {
                self.keys.remove(before);
            }
            self.key(value, place);
            self.find_classes();
        }
    }

    /// Notes where an entry of the row index stands now, its cell already set.
    fn key(&mut self, entry: f64, place: u32) {
        if !entry.is_nan() && !self.keys.set(entry, place) {
            let index = self.shape.row_index.expect("an entry is the row index's");
            self.keys = Keys::new(self.column(index).iter().copied().zip(self.first..), true);
        }
    }

    /// Appends rows, their values one row after another, fitting, and their entries in the row index
    /// no other row's.
    fn append(&mut self, values: &[f64]) {
        self.insert(self.rows, values);
    }

    /// The same before a row there is, or after the last. The rows after it move down, or those
    /// before it up where they are fewer and there is room.
    fn insert(&mut self, at: u32, values: &[f64]) {
        let columns = self.shape.columns.len();
        let more = values.len().checked_div(columns).unwrap_or(0) as u32;
        if more == 0 {
            return;
        }
        let up = at < self.rows - at && self.first >= more;
        if !up && self.first + self.rows + more > self.room {
            self.make_room(more);
        }
        let (moved, to) = if up { (self.first..self.first + at, self.first - more) } else { (self.first + at..self.first + self.rows, self.first + at + more) };
        self.move_cells(moved.clone(), to);
        if up {
            self.first -= more;
        }
        self.rows += more;
        let place = self.first + at;
        for (place, row) in (place..).zip(values.chunks_exact(columns)) {
            for (column, &value) in (0u32..).zip(row) {
                self.put(column, place, value);
            }
        }
        if let Some(index) = self.shape.row_index {
            self.key_moved(index, to..to + moved.len() as u32);
            for place in place..place + more {
                self.key(self.cells[index as usize * self.room as usize + place as usize], place);
            }
            self.find_classes();
        }
    }

    /// Moves these places of every column to others.
    fn move_cells(&mut self, moved: std::ops::Range<u32>, to: u32) {
        for column in 0..self.shape.columns.len() {
            let from = column * self.room as usize;
            self.cells.copy_within(from + moved.start as usize..from + moved.end as usize, from + to as usize);
        }
    }

    /// Notes where the entries at these places stand now, which stood elsewhere before.
    fn key_moved(&mut self, index: u32, places: std::ops::Range<u32>) {
        for place in places {
            if let Some(entry) = self.at(index, place) {
                self.keys.set(entry, place);
            }
        }
    }

    /// Deletes a row there is, those after it moving up by one. The fewer of those before and after
    /// it are moved.
    fn delete(&mut self, row: u32) {
        let index = self.shape.row_index;
        let place = self.first + row;
        if let Some(entry) = index.and_then(|index| self.at(index, place)) {
            self.keys.remove(entry);
        }
        let end = self.first + self.rows;
        let before = row < self.rows / 2;
        let (moved, to) = if before { (self.first..place, self.first + 1) } else { (place + 1..end, place) };
        self.move_cells(moved.clone(), to);
        self.rows -= 1;
        if before || self.rows == 0 {
            self.first += 1;
        }
        if let Some(index) = index {
            self.key_moved(index, to..to + moved.len() as u32);
            self.find_classes();
        }
    }

    /// Deletes these rows there are, in order and each once, in one pass: the rows between them close
    /// up towards the end that fewer rows have to move from.
    fn delete_all(&mut self, rows: &[u32]) {
        let (Some(&least), Some(&most)) = (rows.first(), rows.last()) else { return };
        let gone = rows.len() as u32;
        if let Some(index) = self.shape.row_index {
            for &row in rows {
                if let Some(entry) = self.at(index, self.first + row) {
                    self.keys.remove(entry);
                }
            }
        }
        // The rows that stay between two deleted, each run of them moved by as many as go before it,
        // or after it.
        let first = self.first;
        let before = most + 1 < self.rows - least;
        let mut moved: Vec<(std::ops::Range<u32>, u32)> = Vec::new();
        if before {
            for (after, &row) in (1..).zip(rows.iter().rev()) {
                let start = rows.len().checked_sub(after as usize + 1).map_or(0, |at| rows[at] + 1);
                moved.push((first + start..first + row, first + start + after));
            }
        } else {
            for (before, &row) in (1..).zip(rows) {
                let end = rows.get(before as usize).copied().unwrap_or(self.rows);
                moved.push((first + row + 1..first + end, first + row + 1 - before));
            }
        }
        for (places, to) in moved.iter().filter(|(places, _)| !places.is_empty()) {
            self.move_cells(places.clone(), *to);
        }
        self.rows -= gone;
        if before {
            self.first += gone;
        }
        if let Some(index) = self.shape.row_index {
            for (places, to) in moved {
                self.key_moved(index, to..to + places.len() as u32);
            }
            self.find_classes();
        }
    }

    /// Puts the rows in this order, each place once.
    fn reorder(&mut self, order: &[u32]) {
        let mut cells = vec![EMPTY; self.cells.len()];
        for (at, own) in (0u32..).zip(cells.chunks_exact_mut((self.room as usize).max(1))) {
            let column = self.column(at);
            own.iter_mut().zip(order).for_each(|(cell, &row)| *cell = column[row as usize]);
        }
        self.cells = cells;
        self.first = 0;
        self.find_keys(true);
    }

    /// The row other than `row` that has this entry, if this column is the row index.
    fn taken(&self, column: u32, row: Option<u32>, value: f64) -> Option<u32> {
        if self.shape.row_index != Some(column) || value.is_nan() {
            return None;
        }
        self.row_with(value).filter(|&with| Some(with) != row)
    }

    /// About how many bytes its cells and keys take.
    pub fn bytes(&self) -> usize {
        (self.cells.len() * size_of::<f64>()) + self.keys.bytes() + self.nearest.len() * 4
    }
}

// ---------- Lookups ----------

/// A cell the model's lines read, `Cycle times[this, mu.class]`, its names already places. In a run
/// every lookup of the model has a number, so a condition that reads one stays as small as it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lookup {
    pub table: TableAt,
    pub column: ColumnAt,
    pub row: RowAt,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TableAt {
    Table(TableId),
    /// The table in the cell another lookup finds.
    Cell(LookupId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnAt {
    /// Known before the run, by any heading or number: its place, from 0.
    Place(u32),
    /// Headed by the MU's class, or the nearest above it.
    MuClass,
    /// Headed by the value an attribute has during the run: an `Object`'s or a `Class`'s id, or a
    /// `String`'s text.
    Of(Value, HeadedBy),
}

/// What a column found during the run is headed by, which its number alone doesn't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadedBy {
    Name,
    Object,
    Class,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowAt {
    /// By its number, from 0.
    Place(u32),
    /// By an entry of the row index known before the run.
    Entry(f64),
    /// By the MU's class, or the nearest above it.
    MuClass,
    /// By the value an attribute has during the run.
    Of(Value),
}

/// An attribute's value, read during the run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Mu(AttributeId),
    Object { object: u32, attribute: AttributeId },
}

impl Value {
    #[inline]
    fn read(self, mu: u32, facts: MuFacts<'_>) -> Option<f64> {
        match self {
            Value::Mu(attribute) => facts.values?.get(mu, attribute),
            Value::Object { object, attribute } => facts.objects?.get(object, attribute),
        }
    }
}

/// What a lookup was for, in words: an entry, a heading or a number.
#[derive(Debug, Clone, PartialEq)]
pub enum Sought {
    /// By number, from 1.
    Number(u32),
    Name(String),
    /// By id, whose name a view knows.
    Object(u32),
    Class(String),
    Time(SimTime),
    Value(f64),
    /// By a value the MU or object doesn't have.
    Nothing,
}

impl std::fmt::Display for Sought {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Sought::Number(number) => write!(f, "#{number}"),
            Sought::Name(name) | Sought::Class(name) => write!(f, "\"{name}\""),
            Sought::Object(object) => write!(f, "object {object}"),
            Sought::Time(time) => f.write_str(&crate::time::format_time_exact(*time)),
            Sought::Value(value) => write!(f, "{value}"),
            Sought::Nothing => f.write_str("a value that isn't there"),
        }
    }
}

/// A line read a cell that has no value, which only the run could know.
#[derive(Debug, Clone, PartialEq)]
pub struct MissingCell {
    pub table: String,
    /// The table's object, unless it is in an attribute or a cell.
    pub object: Option<u32>,
    pub column: Sought,
    pub row: Sought,
    /// Whether there is such a column, and such a row: with both, the cell is empty.
    pub has_column: bool,
    pub has_row: bool,
    /// The MU it was read for.
    pub mu: u32,
    pub time: SimTime,
}

impl std::fmt::Display for MissingCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let MissingCell { table, column, row, mu, time, .. } = self;
        write!(f, "at {} table \"{table}\" had no value for MU {mu} in column {column}, row {row}: ", crate::time::format_time_exact(*time))?;
        match (self.has_column, self.has_row) {
            (false, _) => write!(f, "it has no such column"),
            (_, false) => write!(f, "it has no such row"),
            _ => write!(f, "the cell is empty"),
        }
    }
}

/// Code appended more rows than the table may have.
#[derive(Debug, Clone, PartialEq)]
pub struct TableFull {
    pub table: String,
    pub object: Option<u32>,
    /// How many it has. Rows that don't all fit aren't added.
    pub rows: u32,
    pub limit: u32,
    pub time: SimTime,
}

impl std::fmt::Display for TableFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let TableFull { table, rows, limit, time, .. } = self;
        let time = crate::time::format_time_exact(*time);
        if rows == limit {
            write!(f, "at {time} code appended a row to table \"{table}\", which has {limit} already, its row limit")
        } else {
            write!(f, "at {time} code added more rows to table \"{table}\" than fit: it has {rows}, and its row limit is {limit}")
        }
    }
}

/// A lookup found no value (`Tables::missing` says why).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Missing(pub(crate) LookupId);

/// Where a lookup found its value: for the decision record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Found {
    pub table: TableId,
    pub column: u32,
    pub row: u32,
    pub value: f64,
}

// ---------- A run's tables ----------

/// A table as a model describes it.
#[derive(Debug, Clone)]
pub struct TableDescription {
    /// What errors call it.
    pub name: String,
    pub rows: Arc<Contents>,
    /// Its class's rows, which putting it back gives it: none if its class has none. Tables in
    /// their cells are the model's too, and are put back with it.
    pub class_rows: Option<Arc<Contents>>,
    /// Whether Reset gives it back the rows it has here, or it keeps what code made of them.
    pub reset_to_default: bool,
    pub row_limit: u32,
    /// The file it remembers, and where those code writes from it go (ADR 0047).
    pub csv: TableCsv,
}

impl TableDescription {
    pub fn new(name: impl Into<String>, rows: Contents) -> TableDescription {
        TableDescription { name: name.into(), rows: Arc::new(rows), class_rows: None, reset_to_default: true, row_limit: ROW_LIMIT, csv: TableCsv::default() }
    }

    /// That its cells hold only tables added before it, so that it isn't within itself as it is added.
    pub(crate) fn check_inner(&self, id: TableId) {
        for rows in std::iter::once(&self.rows).chain(&self.class_rows) {
            for column in rows.shape.inner() {
                let later = rows.column(column).iter().find(|&&inner| inner >= f64::from(id));
                assert!(later.is_none(), "table \"{}\" holds table {later:?} in a cell, which isn't in the model yet", self.name);
            }
        }
    }
}

/// What a model says of its tables, the same for every run.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModelTables {
    pub(crate) tables: Vec<TableDescription>,
    /// By table: the object it is, if it is one.
    pub(crate) objects: Vec<Option<u32>>,
    pub(crate) lookups: Vec<Lookup>,
    pub(crate) classes: Arc<ClassTree>,
    /// The Sources working off an order list, by id.
    pub(crate) orders: Vec<(u32, Arc<SourceOrders>)>,
}

impl ModelTables {
    /// That the tables in this one's cells, at any depth, are in the model and it isn't one of them.
    pub(crate) fn check_within(&self, id: TableId) {
        let rows = |table: TableId| {
            let table = &self.tables[table as usize];
            [Some(table.rows.clone()), table.class_rows.clone()].into_iter().flatten()
        };
        for inner in rows(id).flat_map(|rows| rows.inner_tables().collect::<Vec<_>>()) {
            assert!(inner < self.tables.len() as f64, "table \"{}\" holds table {inner} in a cell, which isn't in the model", self.tables[id as usize].name);
        }
        let itself = holds(rows(id).flat_map(|rows| rows.inner_tables().collect::<Vec<_>>()), id, rows);
        assert!(!itself, "table \"{}\" lies within itself", self.tables[id as usize].name);
    }

    /// That every order list has the columns its Source reads, and MUs for every product in it.
    pub(crate) fn check_orders(&self) {
        let mut made = vec![false; self.classes.names.len()];
        self.classes.mu_kinds.iter().filter(|_| !self.orders.is_empty()).for_each(|&class| made[class as usize] = true);
        for (source, orders) in &self.orders {
            let table = self.tables.get(orders.table as usize).unwrap_or_else(|| panic!("Source {source} works off table {}, which isn't in the model", orders.table));
            let columns = table.rows.shape.columns();
            let is = |column: u32, fits: fn(&Type) -> bool, what: &str| {
                assert!(columns.get(column as usize).is_some_and(|column| fits(&column.ty)), "Source {source}'s order list \"{}\" has no column #{} that holds {what}", table.name, column + 1);
            };
            is(orders.product, |ty| matches!(ty, Type::Class(_)), "a class");
            is(orders.count, |ty| *ty == Type::Int, "a count");
            if let Some(start) = orders.start {
                is(start, |ty| *ty == Type::Time, "a time");
            }
            for &(column, _) in &orders.values {
                is(column, |_| true, "a value");
            }
            for rows in std::iter::once(&table.rows).chain(&table.class_rows) {
                let without = rows.column(orders.product).iter().find(|&&product| !product.is_nan() && !made.get(product as usize).is_some_and(|&made| made));
                assert!(without.is_none(), "order list \"{}\" has class {without:?}, which no MU kind is of", table.name);
            }
        }
    }
}

/// Whether `sought` is one of the tables `from`, or lies in the cells of one, at any depth. `rows`
/// gives all rows a table has.
fn holds<R: Iterator<Item = Arc<Contents>>>(from: impl Iterator<Item = f64>, sought: TableId, rows: impl Fn(TableId) -> R) -> bool {
    let mut left: Vec<TableId> = from.map(|table| table as TableId).collect();
    let mut seen: HashSet<TableId> = HashSet::new();
    while let Some(table) = left.pop() {
        if table == sought {
            return true;
        }
        if seen.insert(table) {
            left.extend(rows(table).flat_map(|rows| rows.inner_tables().collect::<Vec<_>>()).map(|table| table as TableId));
        }
    }
    false
}

/// One table in a run.
#[derive(Debug, Clone)]
struct Table {
    now: Arc<Contents>,
    /// What Reset puts back.
    configured: Arc<Contents>,
    reset_to_default: bool,
    row_limit: u32,
    /// Whether code changed its rows since the run began.
    changed: bool,
    /// Whether what Reset puts back is code's, which the model doesn't have.
    unsaved: bool,
}

/// Every table of a run: beside the objects, so no object grows and a model without tables carries
/// nothing of them. A copy, as a checkpoint takes one, shares every table's rows until one of the
/// two changes them.
#[derive(Debug, Clone)]
pub struct Tables {
    tables: Vec<Table>,
    model: Arc<ModelTables>,
    /// Found from an object, by its id.
    by_object: Arc<Vec<u32>>,
    objects: u32,
    /// How far each Source working off one of them has come.
    orders: Orders,
    /// Each one's file (ADR 0047), kept apart so that no lookup steps over it.
    csv: Arc<Vec<TableCsv>>,
}

/// A table as the run's state reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRows {
    pub table: TableId,
    /// The object it is, unless it is in an attribute or a cell.
    pub object: Option<u32>,
    /// Its rows now, shared with the run: no copy is made unless code changes them while someone
    /// still holds these.
    pub rows: Arc<Contents>,
    /// Code's rows that are the table's own from now on, which the model it was built from doesn't
    /// have (`reset_to_default` false, or changes kept at Reset): what to save.
    pub to_save: Option<Arc<Contents>>,
    pub reset_to_default: bool,
    pub row_limit: u32,
    pub csv: TableCsv,
}

/// Why code's change of a table wasn't made.
#[derive(Debug)]
pub(crate) enum Unwritten {
    Refused(TableError),
    /// Too many rows, which ends the run.
    Full,
}

impl From<TableError> for Unwritten {
    fn from(error: TableError) -> Unwritten {
        Unwritten::Refused(error)
    }
}

/// A change of several of a table's rows, or of all, as a debugger is told of it.
#[derive(Debug, Clone, PartialEq)]
pub enum TableChange {
    /// So many rows after the last, or before this one.
    Insert { rows: u32, before: Option<u32> },
    /// So many rows.
    Delete(u32),
    Clear,
    /// By so many columns.
    Sort(u32),
    TakeFirst,
    TakeLast,
    /// The rows of this table appended.
    CopyRows(TableId),
    /// Its rows replaced by those of the file code named, or of the one it remembers.
    ReadCsv(Option<Arc<str>>),
    /// Not a change of the table: its rows written into a file.
    WriteCsv(Option<Arc<str>>),
}

/// What is done, before the table's name: `insert 2 rows before row #3 of`.
impl std::fmt::Display for TableChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = |count: u32| if count == 1 { "" } else { "s" };
        match self {
            TableChange::Insert { rows, before: None } => write!(f, "append {rows} row{} to", s(*rows)),
            TableChange::Insert { rows, before: Some(row) } => write!(f, "insert {rows} row{} before row #{} of", s(*rows), u64::from(*row) + 1),
            TableChange::Delete(rows) => write!(f, "delete {rows} row{} of", s(*rows)),
            TableChange::Clear => write!(f, "delete every row of"),
            TableChange::Sort(columns) => write!(f, "sort by {columns} column{}", s(*columns)),
            TableChange::TakeFirst => write!(f, "take the first row of"),
            TableChange::TakeLast => write!(f, "take the last row of"),
            TableChange::CopyRows(from) => write!(f, "append the rows of table #{} to", u64::from(*from) + 1),
            TableChange::ReadCsv(Some(file)) => write!(f, "read {file} into"),
            TableChange::ReadCsv(None) => write!(f, "read its CSV file into"),
            TableChange::WriteCsv(Some(file)) => write!(f, "write {file} from"),
            TableChange::WriteCsv(None) => write!(f, "write its CSV file from"),
        }
    }
}

/// A change to a table by hand, from outside a run: a change to the model, so it stays over Reset.
/// Columns and rows go by their places, from 0, as the run's state shows them.
#[derive(Debug, Clone, PartialEq)]
pub enum TableEdit {
    /// An empty cell is `EMPTY`.
    SetCell { column: u32, row: u32, to: SetTo },
    /// One value for each column.
    Append(Vec<SetTo>),
    Delete(u32),
    /// Every row anew, one value after another, row by row, as pasted.
    Rows(Arc<Vec<SetTo>>),
    /// Its class's rows again, as at first.
    Restore,
    ResetToDefault(bool),
    RowLimit(u32),
    /// The file it remembers.
    CsvFile(Option<Arc<str>>),
    CsvWrites(CsvWrites),
}

impl Tables {
    pub(crate) fn new(model: ModelTables, objects: u32) -> Tables {
        let tables = model
            .tables
            .iter()
            .map(|table| Table {
                now: table.rows.clone(),
                configured: table.rows.clone(),
                reset_to_default: table.reset_to_default,
                row_limit: table.row_limit,
                changed: false,
                unsaved: false,
            })
            .collect();
        let mut by_object = vec![NOWHERE; model.objects.iter().flatten().max().map_or(0, |&last| last as usize + 1)];
        for (table, object) in (0..).zip(&model.objects) {
            if let Some(object) = object {
                by_object[*object as usize] = table;
            }
        }
        let orders = Orders::new(&model.orders, &model.classes);
        let csv = Arc::new(model.tables.iter().map(|table| table.csv.clone()).collect());
        Tables { tables, model: Arc::new(model), by_object: Arc::new(by_object), objects, orders, csv }
    }

    // ---- Order lists ----

    /// What a Source working off an order list, without an MU, does now.
    pub(crate) fn next_order(&mut self, source: u32, now: SimTime) -> crate::orders::Next {
        match self.orders.table_of(source) {
            Some(table) => self.orders.next(source, &self.tables[table as usize].now, now),
            None => crate::orders::Next::Wait,
        }
    }

    /// The attributes that the order of the MU a Source just made gives it.
    pub(crate) fn order_values(&mut self, source: u32) -> Vec<(AttributeId, f64)> {
        match self.orders.table_of(source) {
            Some(table) => self.orders.values(source, &self.tables[table as usize].now).collect(),
            None => Vec::new(),
        }
    }

    /// The Sources' progress, and what each waits for.
    pub(crate) fn orders(&mut self) -> &mut Orders {
        &mut self.orders
    }

    /// Every Source working off an order list, by id.
    pub fn report_orders(&self) -> Vec<OrderProgress> {
        self.orders.report(|table| &self.tables[table as usize].now)
    }

    pub fn classes(&self) -> &ClassTree {
        &self.model.classes
    }

    /// The table that this object is.
    pub fn of_object(&self, object: u32) -> Option<TableId> {
        self.by_object.get(object as usize).copied().and_then(somewhere)
    }

    /// The object that this table is, if it is one.
    fn object_of(&self, table: TableId) -> Option<u32> {
        self.model.objects.get(table as usize).copied().flatten()
    }

    /// The table's rows now.
    #[inline]
    pub fn get(&self, table: TableId) -> Option<&Contents> {
        self.tables.get(table as usize).map(|table| &*table.now)
    }

    /// The same, shared.
    pub fn share(&self, table: TableId) -> Option<Arc<Contents>> {
        self.tables.get(table as usize).map(|table| table.now.clone())
    }

    pub fn name(&self, table: TableId) -> Option<&str> {
        self.model.tables.get(table as usize).map(|table| table.name.as_str())
    }

    /// The value a lookup finds for the MU, or that there is none.
    #[inline]
    pub(crate) fn read(&self, lookup: LookupId, mu: &MoveableUnit, facts: MuFacts<'_>) -> Result<f64, Missing> {
        self.find(lookup, mu, facts).map(|(_, _, _, value)| value).ok_or(Missing(lookup))
    }

    /// The same, with where it stands.
    pub(crate) fn read_noting(&self, lookup: LookupId, mu: &MoveableUnit, facts: MuFacts<'_>) -> Result<Found, Missing> {
        let (table, column, place, value) = self.find(lookup, mu, facts).ok_or(Missing(lookup))?;
        Ok(Found { table, column, row: place - self.tables[table as usize].now.first, value })
    }

    /// The table, column, place in the column's room and value a lookup finds.
    #[inline]
    fn find(&self, lookup: LookupId, mu: &MoveableUnit, facts: MuFacts<'_>) -> Option<(TableId, u32, u32, f64)> {
        let lookup = self.model.lookups.get(lookup as usize)?;
        let table = match lookup.table {
            TableAt::Table(table) => table,
            TableAt::Cell(inner) => self.find_inner(inner, mu, facts)?,
        };
        let contents = &*self.tables.get(table as usize)?.now;
        let column = column_at(contents, lookup.column, mu, facts)?;
        let place = place_at(contents, lookup.row, mu, facts)?;
        contents.at(column, place).map(|value| (table, column, place, value))
    }

    /// The table in the cell a lookup finds. Apart, since `find` calls itself through it.
    #[inline(never)]
    fn find_inner(&self, lookup: LookupId, mu: &MoveableUnit, facts: MuFacts<'_>) -> Option<TableId> {
        self.find(lookup, mu, facts).map(|(_, _, _, table)| table as TableId)
    }

    /// What a lookup that found no value was for.
    #[cold]
    #[inline(never)]
    pub(crate) fn missing(&self, Missing(lookup): Missing, mu: &MoveableUnit, facts: MuFacts<'_>, time: SimTime) -> RunError {
        let mut at = self.model.lookups[lookup as usize];
        // The innermost table that has no value.
        let table = loop {
            match at.table {
                TableAt::Table(table) => break table,
                TableAt::Cell(inner) => match self.find_inner(inner, mu, facts) {
                    Some(table) => break table,
                    None => at = self.model.lookups[inner as usize],
                },
            }
        };
        let texts = facts.texts;
        let contents = &*self.tables[table as usize].now;
        let shape = &contents.shape;
        let classes = &shape.classes;
        let mu_class = || classes.of_mu_kind(mu.kind()).and_then(|class| classes.name(class)).map_or(Sought::Nothing, |name| Sought::Class(name.to_string()));
        let column = match at.column {
            ColumnAt::Place(place) => shape.columns.get(place as usize).filter(|column| !column.label.is_empty()).map_or(Sought::Number(place + 1), |column| Sought::Name(column.label.clone())),
            ColumnAt::MuClass => mu_class(),
            ColumnAt::Of(value, by) => value.read(mu.id, facts).map_or(Sought::Nothing, |value| match by {
                HeadedBy::Name => texts.and_then(|texts| texts.text(value)).map_or(Sought::Value(value), |text| Sought::Name(text.to_string())),
                HeadedBy::Object => Sought::Object(value as u32),
                HeadedBy::Class => classes.name(value as ClassId).map_or(Sought::Value(value), |name| Sought::Class(name.to_string())),
            }),
        };
        let entry = |value: f64| shape.row_index.map_or(Sought::Value(value), |index| shape.sought(index, value, texts));
        let row = match at.row {
            RowAt::Place(place) => Sought::Number(place + 1),
            RowAt::Entry(value) => entry(value),
            RowAt::MuClass => mu_class(),
            RowAt::Of(value) => value.read(mu.id, facts).map_or(Sought::Nothing, entry),
        };
        RunError::MissingCell(Box::new(MissingCell {
            table: self.model.tables[table as usize].name.clone(),
            object: self.object_of(table),
            column,
            row,
            has_column: column_at(contents, at.column, mu, facts).is_some(),
            has_row: place_at(contents, at.row, mu, facts).is_some(),
            mu: mu.id,
            time,
        }))
    }

    pub(crate) fn full(&self, table: TableId, time: SimTime) -> RunError {
        let Table { row_limit, ref now, .. } = self.tables[table as usize];
        RunError::TableFull(Box::new(TableFull { table: self.model.tables[table as usize].name.clone(), object: self.object_of(table), rows: now.rows(), limit: row_limit, time }))
    }

    // ---- Changes by code ----

    fn table(&self, table: TableId) -> Result<&Table, TableError> {
        self.tables.get(table as usize).ok_or_else(|| TableError::other(format!("the model has no table {table}")))
    }

    fn named(&self, table: TableId) -> String {
        format!("table \"{}\"", self.name(table).unwrap_or_default())
    }

    fn check_place(&self, table: TableId, contents: &Contents, column: Option<u32>, row: Option<u32>) -> Result<(), TableError> {
        if let Some(column) = column.filter(|&column| column >= contents.columns()) {
            return Err(TableError::new(TableErrorKind::NoColumn, format!("{} has {} columns, no column #{}", self.named(table), contents.columns(), u64::from(column) + 1)));
        }
        match row.filter(|&row| row >= contents.rows()) {
            Some(row) => Err(TableError::new(TableErrorKind::NoRow, format!("{} has {} rows, no row #{}", self.named(table), contents.rows(), u64::from(row) + 1))),
            None => Ok(()),
        }
    }

    /// Whether this value may stand in this column, of the row at `row` or a new one, and if not, why.
    #[allow(clippy::too_many_arguments)]
    fn check_value(&self, table: TableId, contents: &Contents, column: u32, row: Option<u32>, value: f64, by_code: bool, texts: Option<&Texts>) -> Result<(), TableError> {
        let shape = &contents.shape;
        let Column { ty, label, .. } = &shape.columns[column as usize];
        let refused = |kind: TableErrorKind, why: String| Err(TableError::new(kind, format!("{}: {why}", self.named(table))));
        if !value.is_nan() {
            if by_code && matches!(ty, Type::Table | Type::List(_) | Type::Function) {
                return refused(TableErrorKind::Other, format!("column \"{label}\" holds {ty}s, which code can't set"));
            }
            if matches!(ty, Type::Table | Type::List(_)) {
                if value < 0.0 || value.fract() != 0.0 || value >= self.tables.len() as f64 {
                    return refused(TableErrorKind::Other, format!("column \"{label}\" can't hold table {value}, which the model doesn't have"));
                }
                // By hand alone, so what this costs never falls to an event.
                let rows = |table: TableId| {
                    let at = &self.tables[table as usize];
                    [at.now.clone(), at.configured.clone(), self.class_rows(table)].into_iter()
                };
                if holds(std::iter::once(value), table, rows) {
                    return refused(TableErrorKind::Other, format!("column \"{label}\" can't hold table {value}: the table would lie within itself"));
                }
            }
        }
        if let Some(why) = shape.unfit(column, value, texts, self.objects) {
            return refused(TableErrorKind::WrongType, why);
        }
        if !self.orders.is_empty() {
            if let Some(why) = self.orders.refuses(table, column, value, by_code, &shape.classes) {
                return refused(TableErrorKind::Other, why);
            }
        }
        match contents.taken(column, row, value) {
            Some(with) => refused(TableErrorKind::TakenEntry, format!("row #{} has {} in its row index already, and two rows can't have the same", with + 1, shape.sought(column, value, texts))),
            None => Ok(()),
        }
    }

    pub(crate) fn set_cell(&mut self, table: TableId, column: u32, row: u32, value: f64, texts: Option<&Texts>) -> Result<(), TableError> {
        let contents = &self.table(table)?.now;
        self.check_place(table, contents, Some(column), Some(row))?;
        self.check_value(table, contents, column, Some(row), value, true, texts)?;
        self.change(table).set(column, row, value);
        Ok(())
    }

    /// Inserts rows before a row, or after the last with none, their values one row of `width` after
    /// another, one for each column. All of them are checked before any is.
    pub(crate) fn insert(&mut self, table: TableId, before: Option<u32>, width: u32, values: &[f64], texts: Option<&Texts>) -> Result<(), Unwritten> {
        let Table { now, row_limit, .. } = self.table(table)?;
        let at = before.unwrap_or(now.rows());
        if at != now.rows() {
            self.check_place(table, now, None, Some(at))?;
        }
        if values.is_empty() && width == 0 {
            return Ok(());
        }
        let columns = now.columns();
        if width != columns {
            return Err(TableError::other(format!("{} has {columns} columns, and the row has {width} values", self.named(table))).into());
        }
        if !values.len().is_multiple_of(columns as usize) {
            return Err(TableError::other(format!("{} has {columns} columns, which {} values don't fill whole rows of", self.named(table), values.len())).into());
        }
        for row in values.chunks_exact(columns as usize) {
            for (column, &value) in (0u32..).zip(row) {
                self.check_value(table, now, column, None, value, true, texts)?;
            }
        }
        let rows = values.len() / columns as usize;
        self.check_entries(table, now, values, texts)?;
        if now.rows() as usize + rows > *row_limit as usize {
            return Err(Unwritten::Full);
        }
        if rows > 0 {
            let had = now.rows();
            self.change(table).insert(at, values);
            self.orders.inserted(table, at, rows as u32, had);
        }
        Ok(())
    }

    /// That no two of these new rows have the same entry for the row index.
    fn check_entries(&self, table: TableId, contents: &Contents, values: &[f64], texts: Option<&Texts>) -> Result<(), TableError> {
        let columns = contents.columns() as usize;
        let Some(index) = contents.shape.row_index.filter(|_| values.len() > columns) else { return Ok(()) };
        let mut seen: HashSet<u64, BuildHasherDefault<KeyHasher>> = HashSet::with_capacity_and_hasher(values.len() / columns, BuildHasherDefault::default());
        let entries = values.iter().skip(index as usize).step_by(columns).filter(|entry| !entry.is_nan());
        match entries.into_iter().find(|&&entry| !seen.insert(bits(entry))) {
            Some(&twice) => {
                Err(TableError::new(TableErrorKind::TakenEntry, format!("{}: two of the new rows have {} in the row index, and two rows can't have the same", self.named(table), contents.shape.sought(index, twice, texts))))
            }
            None => Ok(()),
        }
    }

    fn check_row(&self, table: TableId, contents: &Contents, values: &[f64], by_code: bool, texts: Option<&Texts>) -> Result<(), TableError> {
        if values.len() != contents.columns() as usize {
            return Err(TableError::other(format!("{} has {} columns, and the row has {} values", self.named(table), contents.columns(), values.len())));
        }
        (0u32..).zip(values).try_for_each(|(column, &value)| self.check_value(table, contents, column, None, value, by_code, texts))
    }

    /// Appends the rows of another table, or of the table itself, to a table with columns of the
    /// same types in the same order.
    pub(crate) fn copy_rows(&mut self, from: TableId, to: TableId, texts: Option<&Texts>) -> Result<(), Unwritten> {
        let (rows, own) = (self.table(from)?.now.clone(), &self.table(to)?.now);
        let (columns, own) = (rows.shape.columns(), own.shape.columns());
        if columns.len() != own.len() {
            return Err(TableError::other(format!("{} has {} columns and {} {}, so its rows can't be copied there", self.named(from), columns.len(), self.named(to), own.len())).into());
        }
        // A narrower object or class is judged by its values, below.
        let alike = |from: &Type, to: &Type| match (from, to) {
            (Type::Int, Type::Float) => true,
            (Type::Enum(from), Type::Enum(to)) => from == to,
            (from, to) => std::mem::discriminant(from) == std::mem::discriminant(to),
        };
        if let Some((from_column, to_column)) = columns.iter().zip(own).find(|(from, to)| !alike(&from.ty, &to.ty)) {
            let reason = format!("column \"{}\" of {} holds {}, and column \"{}\" of {} {}", from_column.label, self.named(from), from_column.ty, to_column.label, self.named(to), to_column.ty);
            return Err(TableError::new(TableErrorKind::WrongType, reason).into());
        }
        let values: Vec<f64> = (0..rows.rows()).flat_map(|row| (0..rows.columns()).map(move |column| (column, row))).map(|(column, row)| rows.cell(column, row).unwrap_or(EMPTY)).collect();
        self.insert(to, None, rows.columns(), &values, texts)
    }

    pub(crate) fn delete(&mut self, table: TableId, row: u32) -> Result<(), TableError> {
        self.check_place(table, &self.table(table)?.now, None, Some(row))?;
        self.change(table).delete(row);
        self.orders.deleted(table, &[row]);
        Ok(())
    }

    /// Deletes several rows, given in any order: one named twice goes once.
    pub(crate) fn delete_all(&mut self, table: TableId, mut rows: Vec<u32>) -> Result<(), TableError> {
        let now = &self.table(table)?.now;
        if !rows.is_sorted() {
            rows.sort_unstable();
        }
        rows.dedup();
        self.check_place(table, now, None, rows.last().copied())?;
        if !rows.is_empty() {
            self.change(table).delete_all(&rows);
            self.orders.deleted(table, &rows);
        }
        Ok(())
    }

    pub(crate) fn clear(&mut self, table: TableId) -> Result<(), TableError> {
        let now = &self.table(table)?.now;
        if now.rows() > 0 {
            let none = Arc::new(Contents::none(now.shape.clone()));
            self.orders.changed(table);
            let own = &mut self.tables[table as usize];
            own.now = none;
            own.changed = true;
            self.orders.replaced(table, 0);
        }
        Ok(())
    }

    pub(crate) fn rows_of(&self, table: TableId) -> Result<&Contents, TableError> {
        Ok(&self.table(table)?.now)
    }

    /// Its file and where code's go.
    pub(crate) fn csv(&self, table: TableId) -> Result<&TableCsv, TableError> {
        self.table(table)?;
        Ok(&self.csv[table as usize])
    }

    /// Gives the table these rows for code, one value after another, row by row: as a file has them,
    /// so each is checked as if appended, against the others alone. All of them, or none.
    pub(crate) fn read_rows(&mut self, table: TableId, values: &[f64], texts: Option<&Texts>) -> Result<(), Unwritten> {
        let Table { now, row_limit, .. } = self.table(table)?;
        let columns = now.columns() as usize;
        if values.len() / columns.max(1) > *row_limit as usize {
            return Err(Unwritten::Full);
        }
        let rows = Contents::new(now.shape.clone(), values).map_err(|problems| self.of_file(table, problems[0].to_string()))?;
        let none = Contents::none(now.shape.clone());
        for row in values.chunks_exact(columns.max(1)) {
            for (column, &value) in (0u32..).zip(row) {
                self.check_value(table, &none, column, None, value, true, texts)?;
            }
        }
        let count = rows.rows();
        self.orders.changed(table);
        let own = &mut self.tables[table as usize];
        own.now = Arc::new(rows);
        own.changed = true;
        self.orders.replaced(table, count);
        Ok(())
    }

    fn of_file(&self, table: TableId, why: String) -> TableError {
        TableError::new(TableErrorKind::BadFile, format!("{}: {why}", self.named(table)))
    }

    /// Reorders the rows by these columns, those alike staying in their order (`search::order`).
    pub(crate) fn sort<'n>(&mut self, table: TableId, by: &[SortBy<'_>], texts: Option<&Texts>, object_name: &dyn Fn(u32) -> Option<&'n str>) -> Result<(), TableError> {
        let order = search::order(&self.table(table)?.now, by, texts, object_name).map_err(|error| self.of(table, error))?;
        if !order.is_sorted() {
            self.change(table).reorder(&order);
            self.orders.reordered(table, &order);
        }
        Ok(())
    }

    /// Deletes the first or the last row and gives its cells, `None` where there is no row.
    pub(crate) fn take(&mut self, table: TableId, last: bool) -> Result<Option<Vec<f64>>, TableError> {
        let now = &self.table(table)?.now;
        let Some(end) = now.rows().checked_sub(1) else { return Ok(None) };
        let row = if last { end } else { 0 };
        let cells = now.row(row).collect();
        self.change(table).delete(row);
        self.orders.deleted(table, &[row]);
        Ok(Some(cells))
    }

    // ---- Searching ----

    /// A condition worked out for the table's rows now.
    pub fn search<'a>(&'a self, table: TableId, condition: &[Term<'a>], texts: Option<&'a Texts>) -> Result<Search<'a>, TableError> {
        Search::new(&self.table(table)?.now, condition, texts).map_err(|error| self.of(table, error))
    }

    /// A figure of a column's cells, `None` where all are empty.
    pub fn figure(&self, table: TableId, column: ColumnBy<'_>, figure: ColumnFigure) -> Result<Option<f64>, TableError> {
        search::figure(&self.table(table)?.now, column, figure).map_err(|error| self.of(table, error))
    }

    /// The error with the table's name before it.
    #[cold]
    fn of(&self, table: TableId, error: TableError) -> TableError {
        TableError { reason: format!("{}: {}", self.named(table), error.reason), ..error }
    }

    /// The row of the order this Source is at, one past the last once it is past them all, or `None`
    /// if it works off no order list.
    pub fn current_order(&self, source: u32) -> Option<u32> {
        self.orders.row_of(source)
    }

    /// Gives the table its class's rows again, and so each table in their cells.
    pub(crate) fn restore(&mut self, table: TableId) -> Result<(), TableError> {
        self.table(table)?;
        for table in self.with_inner(table) {
            let rows = self.class_rows(table);
            let own = &mut self.tables[table as usize];
            own.now = rows;
            own.changed = true;
            self.orders.replaced(table, own.now.rows());
            self.orders.changed(table);
        }
        Ok(())
    }

    /// The rows the table's class gives it.
    fn class_rows(&self, table: TableId) -> Arc<Contents> {
        let table = &self.model.tables[table as usize];
        table.class_rows.clone().unwrap_or_else(|| Arc::new(Contents::none(table.rows.shape.clone())))
    }

    /// The table, and those in the cells of its class's rows, at any depth.
    fn with_inner(&self, table: TableId) -> Vec<TableId> {
        let mut found = vec![table];
        let mut at = 0;
        while let Some(&table) = found.get(at) {
            at += 1;
            let rows = self.class_rows(table);
            for column in rows.shape.inner() {
                found.extend(rows.column(column).iter().filter(|inner| !inner.is_nan()).map(|&inner| inner as TableId));
            }
        }
        found
    }

    /// The table's rows, to change for code: a copy of its own if anything else holds them.
    fn change(&mut self, table: TableId) -> &mut Contents {
        self.orders.changed(table);
        let table = &mut self.tables[table as usize];
        table.changed = true;
        Arc::make_mut(&mut table.now)
    }

    // ---- Changes by hand ----

    /// Makes a change by hand: to the rows now, and to those Reset puts back. Where code has made
    /// them differ, the row is the one with the same entry in the row index, or without one, of the
    /// same number.
    pub(crate) fn edit(&mut self, table: TableId, edit: &TableEdit, mut texts: Option<&mut Texts>) -> Result<(), TableError> {
        let Table { now, configured, .. } = self.table(table)?;
        let (now, configured) = (now.clone(), configured.clone());
        let mut number = |to: &SetTo| match to {
            SetTo::Number(value) => Ok(*value),
            SetTo::Text(text) => texts.as_deref_mut().and_then(|texts| texts.value(text)).ok_or_else(|| TableError::other(format!("the run has no room for the text \"{text}\""))),
        };
        // Both rows at once while they are the same, which they are until code changes them.
        let together = Arc::ptr_eq(&now, &configured);
        let entry = |row: u32| now.shape.row_index.and_then(|index| now.cell(index, row));
        let there = |row: u32| match entry(row) {
            Some(entry) => configured.row_with(entry),
            None => Some(row).filter(|&row| row < configured.rows()),
        };
        let mut defaults = configured.clone();
        let mut rows = now.clone();
        match edit {
            TableEdit::SetCell { column, row, to } => {
                let value = number(to)?;
                self.check_place(table, &now, Some(*column), Some(*row))?;
                self.check_value(table, &now, *column, Some(*row), value, false, texts.as_deref())?;
                Arc::make_mut(&mut rows).set(*column, *row, value);
                if let Some(row) = there(*row).filter(|&row| !together && configured.taken(*column, Some(row), value).is_none()) {
                    Arc::make_mut(&mut defaults).set(*column, row, value);
                }
            }
            TableEdit::Append(values) => {
                let values = values.iter().map(number).collect::<Result<Vec<f64>, TableError>>()?;
                self.check_row(table, &now, &values, false, texts.as_deref())?;
                if now.rows() >= self.tables[table as usize].row_limit {
                    return Err(TableError::other(format!("{} has {} rows already, its row limit", self.named(table), now.rows())));
                }
                Arc::make_mut(&mut rows).append(&values);
                if !together {
                    let defaults = Arc::make_mut(&mut defaults);
                    // Code may have deleted the row that has its entry.
                    if let Some(row) = configured.shape.row_index.and_then(|index| configured.row_with(values[index as usize])) {
                        defaults.delete(row);
                    }
                    defaults.append(&values);
                }
            }
            TableEdit::Delete(row) => {
                self.check_place(table, &now, None, Some(*row))?;
                Arc::make_mut(&mut rows).delete(*row);
                if let Some(row) = there(*row).filter(|_| !together) {
                    Arc::make_mut(&mut defaults).delete(row);
                }
                self.orders.deleted(table, &[*row]);
            }
            TableEdit::Rows(values) => {
                let values = values.iter().map(number).collect::<Result<Vec<f64>, TableError>>()?;
                let columns = now.columns() as usize;
                let anew = Contents::new(now.shape.clone(), &values).map_err(|problems| TableError::other(format!("{}: {}", self.named(table), problems[0])))?;
                if anew.rows() > self.tables[table as usize].row_limit {
                    return Err(TableError::other(format!("{} can't have {} rows: its row limit is {}", self.named(table), anew.rows(), self.tables[table as usize].row_limit)));
                }
                let empty = Contents::none(now.shape.clone());
                for (at, &value) in values.iter().enumerate() {
                    self.check_value(table, &empty, (at % columns) as u32, None, value, false, texts.as_deref())?;
                }
                return self.replace(table, Arc::new(anew));
            }
            TableEdit::Restore => {
                for table in self.with_inner(table) {
                    self.replace(table, self.class_rows(table))?;
                }
                return Ok(());
            }
            &TableEdit::ResetToDefault(on) => self.tables[table as usize].reset_to_default = on,
            &TableEdit::RowLimit(limit) => self.tables[table as usize].row_limit = limit,
            TableEdit::CsvFile(file) => Arc::make_mut(&mut self.csv)[table as usize].file = file.clone(),
            &TableEdit::CsvWrites(writes) => Arc::make_mut(&mut self.csv)[table as usize].writes = writes,
        }
        let own = &mut self.tables[table as usize];
        own.configured = if together { rows.clone() } else { defaults };
        own.now = rows;
        self.orders.changed(table);
        Ok(())
    }

    /// Gives the table these rows, now and at Reset, which are the model's.
    fn replace(&mut self, table: TableId, rows: Arc<Contents>) -> Result<(), TableError> {
        let own = &mut self.tables[table as usize];
        own.now = rows.clone();
        own.configured = rows;
        own.changed = false;
        own.unsaved = false;
        self.orders.replaced(table, own.now.rows());
        self.orders.changed(table);
        Ok(())
    }

    // ---- Reset ----

    /// The tables as Reset leaves them: each with the rows it was configured with, or with those
    /// code left if it isn't reset, which are its own from then on.
    pub(crate) fn at_reset(&self) -> Tables {
        let mut reset = self.clone();
        for table in &mut reset.tables {
            if !table.reset_to_default {
                table.keep();
            }
            table.now = table.configured.clone();
            table.changed = false;
        }
        reset.orders.begin_again();
        reset
    }

    /// Every table's rows now are what Reset puts back from now on.
    pub(crate) fn keep(&mut self) {
        self.tables.iter_mut().for_each(Table::keep);
    }

    /// Whether what Reset puts back is no longer the model's in some table, so a cell may be the
    /// place of a text the run added.
    pub(crate) fn has_own_rows(&self) -> bool {
        self.tables.iter().zip(&self.model.tables).any(|(table, model)| !Arc::ptr_eq(&table.configured, &model.rows))
    }

    /// Whether a Reset keeps what code made of some table, all of them being kept or not.
    pub(crate) fn is_kept(&self, all: bool) -> bool {
        self.tables.iter().any(|table| table.changed && (all || !table.reset_to_default))
    }

    /// Takes over what another run of the model, further on, has been given by hand: the rows Reset
    /// puts back, and the rows now of every table code hasn't changed. `deleted` are the rows deleted
    /// by hand on its way there, in order: a Source working off such a table goes on at the order it
    /// is at here.
    pub(crate) fn adopt(&mut self, given: &Tables, deleted: &[(TableId, u32)]) {
        self.csv = given.csv.clone();
        for (id, (own, given)) in (0..).zip(self.tables.iter_mut().zip(&given.tables)) {
            own.configured = given.configured.clone();
            own.unsaved = given.unsaved;
            own.reset_to_default = given.reset_to_default;
            own.row_limit = given.row_limit;
            if !own.changed && !Arc::ptr_eq(&own.now, &own.configured) {
                own.now = own.configured.clone();
                deleted.iter().filter(|(table, _)| *table == id).for_each(|&(table, row)| self.orders.deleted(table, &[row]));
                self.orders.replaced(id, own.now.rows());
                self.orders.changed(id);
            }
        }
    }

    /// Every table, by id.
    pub fn report(&self) -> Vec<TableRows> {
        (0..self.tables.len() as TableId)
            .zip(&self.tables)
            .map(|(id, table)| TableRows {
                table: id,
                object: self.object_of(id),
                rows: table.now.clone(),
                to_save: if table.changed && !table.reset_to_default { Some(table.now.clone()) } else { table.unsaved.then(|| table.configured.clone()) },
                reset_to_default: table.reset_to_default,
                row_limit: table.row_limit,
                csv: self.csv[id as usize].clone(),
            })
            .collect()
    }

    /// About how many bytes a checkpoint holds of them: those of the tables code changed, since the
    /// others' rows are the model's.
    pub fn bytes(&self) -> usize {
        self.orders.bytes() + self.tables.len() * size_of::<Table>() + self.tables.iter().filter(|table| !Arc::ptr_eq(&table.now, &table.configured)).map(|table| table.now.bytes()).sum::<usize>()
    }
}

impl Table {
    fn keep(&mut self) {
        if self.changed {
            self.configured = self.now.clone();
            self.unsaved = true;
            self.changed = false;
        }
    }
}

#[inline]
fn column_at(contents: &Contents, at: ColumnAt, mu: &MoveableUnit, facts: MuFacts<'_>) -> Option<u32> {
    let shape = &*contents.shape;
    match at {
        ColumnAt::Place(place) => Some(place).filter(|&place| place < contents.columns()),
        ColumnAt::MuClass => shape.column_of_mu(mu.kind()),
        ColumnAt::Of(value, by) => {
            let value = value.read(mu.id, facts)?;
            match by {
                HeadedBy::Name => shape.column_named(facts.texts?.text(value)?),
                HeadedBy::Object => shape.by_object.find(value),
                HeadedBy::Class => shape.column_of_class(value as ClassId),
            }
        }
    }
}

#[inline]
fn place_at(contents: &Contents, at: RowAt, mu: &MoveableUnit, facts: MuFacts<'_>) -> Option<u32> {
    match at {
        RowAt::Place(row) => (row < contents.rows).then(|| contents.first + row),
        RowAt::Entry(entry) => contents.stands(entry),
        RowAt::MuClass => contents.stands_for(mu.kind()),
        RowAt::Of(value) => contents.stands(value.read(mu.id, facts)?),
    }
}

impl std::fmt::Display for TableProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TableProblem::SameHeading { first, second } => write!(f, "columns #{} and #{} have the same heading", first + 1, second + 1),
            TableProblem::NoIndexColumn { column } => write!(f, "there is no column #{} for the row index", column + 1),
            TableProblem::UnevenRows { cells, columns } => write!(f, "{cells} cells don't fill whole rows of {columns} columns"),
            TableProblem::SameEntry { first, second } => write!(f, "rows #{} and #{} have the same entry in the row index", first + 1, second + 1),
            TableProblem::NoNumber { column, row } => write!(f, "the cell in column #{}, row #{} holds no finite number", column + 1, row + 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, Rng, SeedableRng};

    fn shape(columns: Vec<Column>, row_index: Option<u32>) -> Arc<Shape> {
        Shape::new(columns, row_index, Arc::default()).unwrap()
    }

    fn numbers(row_index: Option<u32>) -> Arc<Shape> {
        shape(vec![Column::named("Order", Type::Float), Column::named("Pieces", Type::Int)], row_index)
    }

    /// Rows of an entry and a count, as a plain list and as a table, changed alike.
    struct Both {
        list: Vec<[f64; 2]>,
        table: Contents,
    }

    impl Both {
        fn check(&self) {
            assert_eq!(self.table.rows() as usize, self.list.len());
            for column in 0..2 {
                assert_eq!(self.table.column(column), self.list.iter().map(|row| row[column as usize]).collect::<Vec<_>>());
            }
            for (at, row) in self.list.iter().enumerate() {
                assert_eq!(self.table.row_of(row[0]), Some(at as u32), "{:?}", row);
                assert_eq!(self.table.row(at as u32).collect::<Vec<_>>(), row);
                assert_eq!(self.table.cell(1, at as u32), Some(row[1]));
            }
            assert_eq!(self.table.cell(0, self.list.len() as u32), None);
        }
    }

    /// Entries close together, in an array, far apart and fractions, hashed.
    #[test]
    fn a_table_changed_in_any_order_finds_every_row_as_a_plain_list_would() {
        for (seed, spread) in [(1, 1.0), (2, 1_000_003.0), (3, 0.25), (4, -1.0)] {
            let mut random = StdRng::seed_from_u64(seed);
            let mut both = Both { list: Vec::new(), table: Contents::none(numbers(Some(0))) };
            let mut next = 0.0;
            for step in 0..3_000 {
                let rows = both.list.len();
                // More rows at first, then fewer: up to several hundred and back.
                match random.random_range(0..10) {
                    0..=5 if step < 1_800 || rows == 0 => {
                        next += 1.0;
                        let row = [next * spread, f64::from(step)];
                        both.list.push(row);
                        both.table.append(&row);
                    }
                    6 if rows > 0 => {
                        next += 1.0;
                        let at = random.random_range(0..rows);
                        both.list[at][0] = next * spread;
                        both.table.set(0, at as u32, next * spread);
                    }
                    _ if rows > 0 => {
                        let at = if step % 3 == 0 { 0 } else { random.random_range(0..rows) };
                        let gone = both.list.remove(at);
                        both.table.delete(at as u32);
                        assert_eq!(both.table.row_of(gone[0]), None);
                    }
                    _ => {}
                }
                if step % 37 == 0 || rows < 4 {
                    both.check();
                }
            }
            both.check();
        }
    }

    /// Several rows inserted, deleted and reordered at any place, the entries found after each.
    #[test]
    fn several_rows_changed_at_once_leave_what_a_plain_list_would() {
        for (seed, spread, index) in [(1, 1.0, Some(0)), (2, 1_000_003.0, Some(0)), (3, 0.25, Some(0)), (4, 1.0, None)] {
            let mut random = StdRng::seed_from_u64(seed);
            let mut both = Both { list: Vec::new(), table: Contents::none(numbers(index)) };
            let mut next = 0.0;
            for step in 0..4_000 {
                let rows = both.list.len();
                let long = if step % 700 < 400 { 3 } else { 1 };
                match random.random_range(0..5) {
                    0 | 1 => {
                        let at = [0, rows, random.random_range(0..=rows)][random.random_range(0..3)];
                        let new: Vec<[f64; 2]> = (0..random.random_range(0..6 * long))
                            .map(|_| {
                                next += 1.0;
                                [next * spread, f64::from(step)]
                            })
                            .collect();
                        both.table.insert(at as u32, new.as_flattened());
                        both.list.splice(at..at, new);
                    }
                    2 | 3 => {
                        // Here and there, or a range, all over the table or near an end.
                        let from = [0, rows / 2, rows.saturating_sub(9)][random.random_range(0..3)];
                        let to = [rows, (from + 9).min(rows)][random.random_range(0..2)];
                        let often = [1, 1, 3, 40][random.random_range(0..4)];
                        let gone: Vec<u32> = (from as u32..to as u32).filter(|_| random.random_range(0..often) == 0).take(12).collect();
                        both.table.delete_all(&gone);
                        for &row in gone.iter().rev() {
                            let gone = both.list.remove(row as usize);
                            assert_eq!(both.table.row_of(gone[0]), None);
                        }
                    }
                    _ => {
                        let mut order: Vec<u32> = (0..rows as u32).collect();
                        for at in 1..rows {
                            order.swap(at, random.random_range(0..=at));
                        }
                        both.table.reorder(&order);
                        both.list = order.iter().map(|&row| both.list[row as usize]).collect();
                    }
                }
                let cells: Vec<f64> = both.list.as_flattened().to_vec();
                assert_eq!(both.table, Contents::new(both.table.shape.clone(), &cells).unwrap());
                if index.is_some() {
                    both.check();
                }
            }
        }
    }

    #[test]
    fn a_table_used_as_a_queue_stays_as_small_as_its_rows() {
        let mut table = Contents::none(numbers(Some(0)));
        for order in 0..200_000 {
            table.append(&[f64::from(order), 1.0]);
            if order >= 100 {
                assert_eq!(table.row_of(f64::from(order - 100)), Some(0));
                table.delete(0);
            }
        }
        assert_eq!((table.rows(), table.row_of(199_999.0), table.row_of(0.0)), (100, Some(99), None));
        assert!(table.bytes() < 20_000, "{} bytes", table.bytes());
        for batch in 0..2_000 {
            let rows: Vec<f64> = (0..50).flat_map(|row| [f64::from(200_000 + batch * 50 + row), 1.0]).collect();
            table.insert(table.rows(), &rows);
            table.delete_all(&(0..50).collect::<Vec<u32>>());
        }
        assert_eq!((table.rows(), table.row_of(299_999.0)), (100, Some(99)));
        assert!(table.bytes() < 20_000, "{} bytes", table.bytes());
        assert!(matches!(table.keys, Keys::Array { .. }), "order numbers close together are read from an array");
    }

    #[test]
    fn numbers_that_are_no_entry_find_nothing() {
        for spread in [1.0, 1e7] {
            let cells: Vec<f64> = (3..8).flat_map(|row| [f64::from(row) * spread, 0.0]).collect();
            let table = Contents::new(numbers(Some(0)), &cells).unwrap();
            assert_eq!(table.row_of(3.0 * spread), Some(0));
            for no_entry in [2.0, 8.0, 3.5, -1.0, -0.5, 0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300] {
                assert_eq!(table.row_of(no_entry * spread), None, "{no_entry}");
            }
        }
        let with_zero = Contents::new(numbers(Some(0)), &[0.0, 1.0]).unwrap();
        assert_eq!(with_zero.row_of(-0.0), Some(0));
        let fractions = Contents::new(numbers(Some(0)), &[-0.0, 1.0, 0.5, 2.0]).unwrap();
        assert_eq!((fractions.row_of(0.0), fractions.row_of(0.5)), (Some(0), Some(1)));
    }

    #[test]
    fn a_class_without_a_row_finds_the_nearest_above_it_that_has_one() {
        // MU, Body and Lid of it, Sedan of Body; the MU kinds are a sedan, a lid and another MU.
        let classes = Arc::new(ClassTree {
            names: ["MU", "Body", "Lid", "Sedan"].map(String::from).to_vec(),
            parents: vec![None, Some(0), Some(0), Some(1)],
            mu_kinds: vec![3, 2, 0],
            objects: Vec::new(),
        });
        let columns = vec![Column::named("Class", Type::Class(None)), Column::named("Time", Type::Time), Column::of_class(1, "Body", Type::Int)];
        let shape = Shape::new(columns, Some(0), classes).unwrap();
        assert_eq!([0, 1, 2].map(|kind| shape.column_of_mu(kind)), [Some(2), None, None]);
        assert_eq!([0, 1, 2, 3, 4].map(|class| shape.column_of_class(class)), [None, Some(2), None, Some(2), None]);
        let mut table = Contents::new(shape, &[1.0, 10.0, EMPTY]).unwrap();
        assert_eq!([0, 1, 2, 3].map(|kind| table.row_of_mu(kind)), [Some(0), None, None, None]);
        table.append(&[0.0, 5.0, EMPTY]);
        assert_eq!([0, 1, 2].map(|kind| table.row_of_mu(kind)), [Some(0), Some(1), Some(1)]);
        table.append(&[3.0, 7.0, EMPTY]);
        assert_eq!((table.row_of_mu(0), table.row_of(3.0), table.row_with(2.0), table.row_of(2.0)), (Some(2), Some(2), None, Some(1)));
        table.delete(0);
        assert_eq!([0, 1, 2].map(|kind| table.row_of_mu(kind)), [Some(1), Some(0), Some(0)]);
        table.set(0, 1, 2.0);
        assert_eq!([0, 1, 2].map(|kind| table.row_of_mu(kind)), [Some(0), Some(1), Some(0)]);
    }

    #[test]
    fn what_makes_no_table_is_said_all_at_once() {
        let twice = vec![Column::named("A", Type::Int), Column::of_object(4, "A", Type::Int), Column::named("A", Type::Int), Column::of_object(4, "B", Type::Int), Column::named("", Type::Int), Column::named("", Type::Int)];
        assert_eq!(
            Shape::new(twice, Some(6), Arc::default()).unwrap_err(),
            [TableProblem::SameHeading { first: 0, second: 2 }, TableProblem::SameHeading { first: 1, second: 3 }, TableProblem::NoIndexColumn { column: 6 }]
        );
        assert_eq!(
            Contents::new(numbers(Some(0)), &[1.0, 1.0, 2.0, f64::INFINITY, 1.0, 1.0, EMPTY, EMPTY, EMPTY, 1.0, 2.0, 1.0]).unwrap_err(),
            [TableProblem::NoNumber { column: 1, row: 1 }, TableProblem::SameEntry { first: 0, second: 2 }, TableProblem::SameEntry { first: 1, second: 5 }]
        );
        assert_eq!(Contents::new(numbers(None), &[1.0]).unwrap_err(), [TableProblem::UnevenRows { cells: 1, columns: 2 }]);
        assert!(Contents::new(numbers(None), &[1.0, 1.0, 1.0, 1.0]).is_ok(), "rows without an index may be alike");
        assert_eq!(Contents::none(shape(Vec::new(), None)).rows(), 0);
    }

    #[test]
    fn tables_are_the_same_by_their_cells_whatever_room_they_lie_in() {
        let made = Contents::new(numbers(Some(0)), &[1.0, EMPTY, 2.0, 5.0]).unwrap();
        let mut grown = Contents::none(numbers(Some(0)));
        for row in [[7.0, 7.0], [1.0, EMPTY], [2.0, 5.0]] {
            grown.append(&row);
        }
        assert_ne!(made, grown);
        grown.delete(0);
        assert_eq!(made, grown);
        grown.set(1, 0, 3.0);
        assert_ne!(made, grown);
    }
}
