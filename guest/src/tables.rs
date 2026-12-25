//! Tables in a run (ADR 0044): reading a cell by its column and row, finding both by what heads
//! them, and changing cells and rows.

use crate::{done, find, some_id, sys, Angle, AttributeValue, Length, Mu, Object, Refusal, Share, Speed, Time};

/// A table of the model, one placed in it or an object's own attribute of the type `Table`. A list
/// is a table of one column without a row index.
///
/// ```ignore
/// let times = Table::named("Cycle times").expect("the model has it");
/// let time = times.get::<Time>(call.this(), mu);
/// ```
///
/// A cell is given as column, then row, each by its place or by what finds it: an object, a class,
/// an MU for its class, a name, and for a row a number too. What finds a place costs a call to
/// crabsim each, however long the table is, so code reading one column often asks for its place
/// once with [`Table::column`] and uses that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Table(pub u32);

/// A column's place in its table, counted from 0. It stays the column's for the whole run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Column(pub u32);

/// A row's place in its table, counted from 0. Deleting a row moves those after it up by one, so
/// a place kept from before may then be another row's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Row(pub u32);

/// A class of the model, an MU class or an object's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Class(pub u32);

impl Class {
    pub fn named(name: &str) -> Option<Class> {
        some_id(sys::find_class(name)).map(Class)
    }

    /// The MU's class.
    pub fn of_mu(mu: Mu) -> Option<Class> {
        some_id(sys::class_of_mu(mu.0 as i32)).map(Class)
    }

    /// The object's class.
    pub fn of_object(object: Object) -> Option<Class> {
        some_id(sys::class_of_object(object.0 as i32)).map(Class)
    }

    pub fn name(self) -> String {
        sys::class_name(self.0 as i32).unwrap_or_default()
    }
}

/// What finds a column of a table: its place, a name, or the object or class heading it, a class
/// without a column of its own finding that of the nearest class above it.
pub trait ColumnKey {
    #[doc(hidden)]
    fn column(self, table: Table) -> Option<Column>;
}

/// What finds a row of a table: its place, or its entry in the table's row index, a class without
/// a row of its own finding that of the nearest class above it. A whole number such as `4711i64` is
/// an entry, the fifth row is `Row(4)`.
pub trait RowKey {
    #[doc(hidden)]
    fn row(self, table: Table) -> Option<Row>;
}

macro_rules! keys {
    ($key:ident, $place:ident, $find:ident: $($ty:ty, |$table:ident, $value:ident| $found:expr;)*) => {
        impl $key for $place {
            fn $find(self, _table: Table) -> Option<$place> {
                Some(self)
            }
        }
        $(impl $key for $ty {
            fn $find(self, table: Table) -> Option<$place> {
                let ($table, $value) = (table.n(), self);
                some_id($found).map($place)
            }
        })*
    };
}

keys! { ColumnKey, Column, column:
    &str, |table, name| sys::column_named(table, name);
    &String, |table, name| sys::column_named(table, name);
    Object, |table, object| sys::column_of_object(table, object.0 as i32);
    Class, |table, class| sys::column_of_class(table, class.0 as i32);
    Mu, |table, mu| sys::column_of_mu(table, mu.0 as i32);
}

/// What an entry is, for `sys::row_of`.
const VALUE: i32 = 0;
const OBJECT: i32 = 1;
const CLASS: i32 = 2;

keys! { RowKey, Row, row:
    &str, |table, name| sys::row_named(table, name);
    &String, |table, name| sys::row_named(table, name);
    Object, |table, object| sys::row_of(table, OBJECT, f64::from(object.0));
    Class, |table, class| sys::row_of(table, CLASS, f64::from(class.0));
    Mu, |table, mu| sys::row_of_mu(table, mu.0 as i32);
    i64, |table, value| sys::row_of(table, VALUE, value as f64);
    f64, |table, value| sys::row_of(table, VALUE, value);
    bool, |table, value| sys::row_of(table, VALUE, f64::from(u8::from(value)));
    Time, |table, time| sys::row_of(table, VALUE, time.0 as f64);
    Length, |table, value| sys::row_of(table, VALUE, value.0);
    Speed, |table, value| sys::row_of(table, VALUE, value.0);
    Share, |table, value| sys::row_of(table, VALUE, value.0);
    Angle, |table, value| sys::row_of(table, VALUE, value.0);
}

/// A value to write into a cell, from any type a cell can have: `Time::from_secs(20).into()`,
/// `"Press".into()`, or [`Cell::EMPTY`].
#[derive(Debug, Clone, PartialEq)]
pub struct Cell(Result<f64, Refusal>);

impl Cell {
    pub const EMPTY: Cell = Cell(Ok(f64::NAN));
}

impl<T: AttributeValue> From<T> for Cell {
    fn from(value: T) -> Cell {
        Cell(value.number())
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Cell {
        text.to_string().into()
    }
}

fn read<T: AttributeValue>(number: f64) -> Option<T> {
    (!number.is_nan()).then(|| T::of(number))
}

impl Table {
    /// The table placed in the model under this name.
    pub fn named(name: &str) -> Option<Table> {
        find(name).and_then(Object::table)
    }

    fn n(self) -> i32 {
        self.0 as i32
    }

    /// How many rows it has now.
    pub fn rows(self) -> usize {
        sys::table_rows(self.n()).max(0) as usize
    }

    pub fn columns(self) -> usize {
        sys::table_columns(self.n()).max(0) as usize
    }

    /// The place of the column this finds, to use again instead of finding it each time.
    pub fn column(self, column: impl ColumnKey) -> Option<Column> {
        column.column(self)
    }

    /// The place of the row this finds.
    pub fn row(self, row: impl RowKey) -> Option<Row> {
        row.row(self)
    }

    /// The cell's value, read as its column's type, `None` where it is empty or there is no such
    /// column or row.
    pub fn get<T: AttributeValue>(self, column: impl ColumnKey, row: impl RowKey) -> Option<T> {
        let (column, row) = (column.column(self)?, row.row(self)?);
        read(sys::cell(self.n(), column.0 as i32, row.0 as i32))
    }

    /// A whole column read in one call, a value for each row.
    pub fn read_column<T: AttributeValue>(self, column: impl ColumnKey) -> Vec<Option<T>> {
        let Some(column) = column.column(self) else { return Vec::new() };
        sys::read_column(self.n(), column.0 as i32).into_iter().map(read).collect()
    }

    /// A whole row read in one call, a value for each column, whose types have to be the same.
    pub fn read_row<T: AttributeValue>(self, row: impl RowKey) -> Vec<Option<T>> {
        let Some(row) = row.row(self) else { return Vec::new() };
        sys::read_row(self.n(), row.0 as i32).into_iter().map(read).collect()
    }

    /// Sets a cell. A change by code goes at Reset, unless the table's `reset_to_default` is false.
    pub fn set(self, column: impl ColumnKey, row: impl RowKey, value: impl Into<Cell>) -> Result<(), Refusal> {
        let column = column.column(self).ok_or_else(|| Refusal("the table has no such column".to_string()))?;
        let row = row.row(self).ok_or_else(|| Refusal("the table has no such row".to_string()))?;
        done(sys::set_cell(self.n(), column.0 as i32, row.0 as i32, value.into().0?))
    }

    /// Appends a row, a value for each column. One more row than the table's `row_limit` ends the
    /// run.
    pub fn append(self, values: impl IntoIterator<Item = Cell>) -> Result<(), Refusal> {
        let values = values.into_iter().map(|value| value.0).collect::<Result<Vec<f64>, Refusal>>()?;
        done(sys::append_row(self.n(), &values))
    }

    /// Deletes a row, those after it moving up by one.
    pub fn delete(self, row: impl RowKey) -> Result<(), Refusal> {
        let row = row.row(self).ok_or_else(|| Refusal("the table has no such row".to_string()))?;
        done(sys::delete_row(self.n(), row.0 as i32))
    }

    /// Gives it its class's rows again.
    pub fn restore(self) -> Result<(), Refusal> {
        done(sys::restore_table(self.n()))
    }
}
