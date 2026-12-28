//! Tables in a run (ADR 0044): reading a cell by its column and row, finding both by what heads
//! them, changing cells and rows, and searching, sorting and adding up rows (ADR 0047).

use crate::{find, some_id, sys, Angle, AttributeValue, Length, Mu, Object, Refusal, Share, Speed, Time};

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

/// A row's place in its table, counted from 0. It is only a number: once rows are inserted, deleted
/// or sorted, a place kept from before may be another row's. An entry of the row index finds its row
/// for good.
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

impl From<i32> for Cell {
    fn from(value: i32) -> Cell {
        i64::from(value).into()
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
    pub fn set(self, column: impl ColumnKey, row: impl RowKey, value: impl Into<Cell>) -> Result<(), TableError> {
        let (column, row) = (self.its_column(column)?, self.its_row(row)?);
        done(sys::set_cell(self.n(), column.0 as i32, row.0 as i32, value.into().0?))
    }

    /// Appends a row, a value for each column. One more row than the table's `row_limit` ends the
    /// run.
    pub fn append(self, values: impl IntoIterator<Item = Cell>) -> Result<(), TableError> {
        done(sys::append_row(self.n(), &numbers(values)?))
    }

    /// Appends several rows, each a value for each column: all of them, or none where one is refused.
    /// More rows than the table's `row_limit` end the run.
    pub fn append_rows<R: IntoIterator<Item = Cell>>(self, rows: impl IntoIterator<Item = R>) -> Result<(), TableError> {
        self.insert(-1, rows)
    }

    /// The same before a row, `Row(0)` being the first. A Source working off the table stays at the
    /// order it is at, so rows inserted before that one aren't made.
    pub fn insert_rows<R: IntoIterator<Item = Cell>>(self, at: impl RowKey, rows: impl IntoIterator<Item = R>) -> Result<(), TableError> {
        let at = self.its_row(at)?;
        self.insert(at.0 as i32, rows)
    }

    fn insert<R: IntoIterator<Item = Cell>>(self, before: i32, rows: impl IntoIterator<Item = R>) -> Result<(), TableError> {
        let mut values: Vec<f64> = Vec::new();
        let mut width = None;
        for (at, row) in (1..).zip(rows) {
            let from = values.len();
            for cell in row {
                values.push(cell.0?);
            }
            let own = values.len() - from;
            if own != *width.get_or_insert(own) {
                return Err(TableError::Refused(format!("row {at} of the new ones has {own} values, and those before it {}", width.unwrap_or_default())));
            }
        }
        done(sys::insert_rows(self.n(), before, width.unwrap_or_default(), &values))
    }

    /// Appends the rows of another table, whose columns have the same types in the same order.
    pub fn copy_rows(self, from: Table) -> Result<(), TableError> {
        done(sys::copy_rows(self.n(), from.n()))
    }

    /// Deletes a row, those after it moving up by one.
    pub fn delete(self, row: impl RowKey) -> Result<(), TableError> {
        let row = self.its_row(row)?;
        done(sys::delete_row(self.n(), row.0 as i32))
    }

    /// Deletes several rows: a range, `..Row(5)` being the first five, or a list of places or of
    /// entries of the row index. All of them, or none if one isn't there. One call is much faster
    /// than a call for each.
    pub fn delete_rows(self, which: impl Rows) -> Result<(), TableError> {
        which.delete(self)
    }

    /// Deletes every row.
    pub fn clear(self) -> Result<(), TableError> {
        done(sys::clear_table(self.n()))
    }

    /// Gives it its class's rows again.
    pub fn restore(self) -> Result<(), TableError> {
        done(sys::restore_table(self.n()))
    }

    /// Replaces its rows with those of a `.csv` file in the models folder, whose first line has the
    /// columns' headings, or with `None` of the file the table remembers. crabsim reads the file once:
    /// until Reset every read of it, by any table and after going back, gives what it held then. A
    /// file this run wrote gives the rows it wrote.
    ///
    /// ```ignore
    /// match orders.read_csv("orders.csv") {
    ///     Err(TableError::NoSuchFile(_)) => log!("no orders yet"),
    ///     done => done?,
    /// }
    /// ```
    pub fn read_csv<'f>(self, file: impl Into<Option<&'f str>>) -> Result<(), TableError> {
        done(sys::read_csv(self.n(), file.into()))
    }

    /// Writes all its rows into a `.csv` file in the models folder, or with `None` into the file the
    /// table remembers. The table's `csv_writes` decides where the file goes in an experiment, or
    /// that none is written, and code can't tell: a write that fails later, such as of a file Excel
    /// has open, shows in the Log. Works in the hook before Reset too.
    pub fn write_csv<'f>(self, file: impl Into<Option<&'f str>>) -> Result<(), TableError> {
        done(sys::write_csv(self.n(), file.into()))
    }

    /// Reads the first row and deletes it: `None` if the table has none.
    pub fn take_first(self) -> Result<Option<TakenRow>, TableError> {
        self.take(false)
    }

    /// Reads the last row and deletes it.
    pub fn take_last(self) -> Result<Option<TakenRow>, TableError> {
        self.take(true)
    }

    fn take(self, last: bool) -> Result<Option<TakenRow>, TableError> {
        match sys::take_row(self.n(), last) {
            Some(cells) => Ok(Some(TakenRow { table: self, cells })),
            None => refused_or(None),
        }
    }

    /// The first row that matches, `None` if none does:
    ///
    /// ```ignore
    /// let due = column("Status").is("open").and(column("Due").below(now()));
    /// if let Some(row) = orders.find(due)? {
    ///     orders.set("Status", row, "begun")?;
    /// }
    /// ```
    ///
    /// A search looks at the rows one block after another, so it costs more the longer the table is,
    /// about 0.3 µs for 1,000 rows and 13 µs for 100,000. Code that searches a long table often
    /// deletes the rows it is done with, or goes on from the last match with [`Table::find_from`].
    /// What an entry of the row index `is` is found at once, whatever the length.
    pub fn find(self, condition: Condition<'_>) -> Result<Option<Row>, TableError> {
        self.find_from(Row(0), condition)
    }

    /// The first row that matches, from this one on: to look on after a match, `Row(row.0 + 1)`.
    pub fn find_from(self, row: impl RowKey, condition: Condition<'_>) -> Result<Option<Row>, TableError> {
        let from = self.its_row(row)?;
        let found = condition.passed(self, |terms| sys::find_row(self.n(), from.0 as i32, terms))?;
        if found == REFUSED { Err(TableError::last()) } else { Ok(some_id(found).map(Row)) }
    }

    /// Every row that matches, in order.
    pub fn find_all(self, condition: Condition<'_>) -> Result<Vec<Row>, TableError> {
        let found = condition.passed(self, |terms| sys::find_rows(self.n(), terms))?;
        found.map(|rows| rows.into_iter().map(Row).collect()).ok_or_else(TableError::last)
    }

    /// How many rows match.
    pub fn count(self, condition: Condition<'_>) -> Result<usize, TableError> {
        let count = condition.passed(self, |terms| sys::count_rows(self.n(), terms))?;
        if count == REFUSED { Err(TableError::last()) } else { Ok(count as usize) }
    }

    /// Reorders the rows by a column, `"Due"`, by one backwards, `descending("Due")`, or by several,
    /// the first deciding before the second. Rows alike keep their order, and empty cells come last.
    /// Texts go by the alphabet, objects and classes by their names, and an enum by the order of its
    /// words. A Source working off the table stays at the order it is at, and what comes after that
    /// now is still to do: delete the orders that are done before (`Object::current_order`), or they
    /// may be made again.
    pub fn sort<'a>(self, by: impl Sorting<'a>) -> Result<(), TableError> {
        let keys = by.keys();
        let terms = keys.iter().map(|key| key.term(self)).collect::<Result<Vec<_>, _>>()?;
        done(sys::sort_table(self.n(), &terms))
    }

    /// The sum of a column's cells that aren't empty, `None` where all are.
    pub fn sum<T: AttributeValue>(self, column: impl ColumnKey) -> Result<Option<T>, TableError> {
        self.figure(column, 0)
    }

    /// The least of them.
    pub fn min<T: AttributeValue>(self, column: impl ColumnKey) -> Result<Option<T>, TableError> {
        self.figure(column, 1)
    }

    /// The most.
    pub fn max<T: AttributeValue>(self, column: impl ColumnKey) -> Result<Option<T>, TableError> {
        self.figure(column, 2)
    }

    /// Their mean. Read a column of `Int`s as `Float` for its fraction.
    pub fn mean<T: AttributeValue>(self, column: impl ColumnKey) -> Result<Option<T>, TableError> {
        self.figure(column, 3)
    }

    fn figure<T: AttributeValue>(self, column: impl ColumnKey, which: i32) -> Result<Option<T>, TableError> {
        let column = self.its_column(column)?;
        let figure = sys::column_figure(self.n(), column.0 as i32, which);
        if figure.is_nan() { refused_or(None) } else { Ok(Some(T::of(figure))) }
    }

    fn its_column(self, column: impl ColumnKey) -> Result<Column, TableError> {
        column.column(self).ok_or_else(|| TableError::NoSuchColumn("the table has no such column".to_string()))
    }

    fn its_row(self, row: impl RowKey) -> Result<Row, TableError> {
        row.row(self).ok_or_else(|| TableError::NoSuchRow("the table has no such row".to_string()))
    }
}

/// What a search says where it was refused.
const REFUSED: i32 = -2;

fn numbers(values: impl IntoIterator<Item = Cell>) -> Result<Vec<f64>, Refusal> {
    values.into_iter().map(|value| value.0).collect()
}

fn done(outcome: i32) -> Result<(), TableError> {
    if outcome != 0 { Ok(()) } else { Err(TableError::last()) }
}

/// Why the last function was refused, or this if it wasn't.
fn refused_or<T>(otherwise: T) -> Result<T, TableError> {
    if sys::refusal_kind() == 0 { Ok(otherwise) } else { Err(TableError::last()) }
}

/// Why crabsim refused something asked of a table, in words that `{error}` gives. Nothing in the
/// table has changed then. `?` ends the run with it, and `match` acts on it:
///
/// ```ignore
/// match orders.append([number.into(), "Lid".into()]) {
///     Err(TableError::TakenEntry(_)) => log!("order {number} is there already"),
///     done => done?,
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TableError {
    NoSuchColumn(String),
    NoSuchRow(String),
    /// A value its column's type doesn't have, or that a column of its type can't be compared with.
    WrongType(String),
    /// An entry that another row has in the row index.
    TakenEntry(String),
    /// There is no such file. The run goes on finding none until Reset.
    NoSuchFile(String),
    /// A file whose rows the table can't take, with the line that is wrong.
    BadFile(String),
    /// A file code may not use: only `.csv` files in the models folder.
    NotAllowed(String),
    /// Anything else, such as a cell code can't write or a change in the hook before Reset.
    Refused(String),
}

impl TableError {
    /// Why the last function was refused.
    fn last() -> TableError {
        let why = sys::refusal();
        match sys::refusal_kind() {
            2 => TableError::NoSuchColumn(why),
            3 => TableError::NoSuchRow(why),
            4 => TableError::WrongType(why),
            5 => TableError::TakenEntry(why),
            6 => TableError::NoSuchFile(why),
            7 => TableError::BadFile(why),
            8 => TableError::NotAllowed(why),
            _ => TableError::Refused(why),
        }
    }

    fn why(&self) -> &str {
        match self {
            TableError::NoSuchColumn(why)
            | TableError::NoSuchRow(why)
            | TableError::WrongType(why)
            | TableError::TakenEntry(why)
            | TableError::NoSuchFile(why)
            | TableError::BadFile(why)
            | TableError::NotAllowed(why)
            | TableError::Refused(why) => why,
        }
    }
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.why())
    }
}

impl std::error::Error for TableError {}

// Either way, so `?` works on an action and on a table in a function that names either.
impl From<TableError> for Refusal {
    fn from(error: TableError) -> Refusal {
        Refusal(error.why().to_string())
    }
}

impl From<Refusal> for TableError {
    fn from(refusal: Refusal) -> TableError {
        TableError::Refused(refusal.0)
    }
}

// ---------- Conditions ----------

/// What a condition or a sort names a column by, as [`ColumnKey`] finds one: its name, its place,
/// or what heads it.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnName<'a> {
    Name(&'a str),
    Place(Column),
    Object(Object),
    Class(Class),
    Mu(Mu),
}

impl<'a> ColumnName<'a> {
    /// The column's place, or its name for crabsim to find with the rest.
    fn find(&self, table: Table) -> Result<Result<i32, &'a str>, TableError> {
        let place = |column: Column| Ok(column.0 as i32);
        Ok(match *self {
            ColumnName::Name(name) => Err(name),
            ColumnName::Place(column) => place(column),
            ColumnName::Object(object) => place(table.its_column(object)?),
            ColumnName::Class(class) => place(table.its_column(class)?),
            ColumnName::Mu(mu) => place(table.its_column(mu)?),
        })
    }
}

macro_rules! column_names {
    ($($ty:ty, |$name:ident| $of:expr;)*) => {
        $(impl<'a> From<$ty> for ColumnName<'a> {
            fn from($name: $ty) -> ColumnName<'a> {
                $of
            }
        }

        impl<'a> From<$ty> for SortKey<'a> {
            fn from(name: $ty) -> SortKey<'a> {
                ascending(name)
            }
        }

        impl<'a> Sorting<'a> for $ty {
            fn keys(self) -> Vec<SortKey<'a>> {
                vec![self.into()]
            }
        })*
    };
}

column_names! {
    &'a str, |name| ColumnName::Name(name);
    &'a String, |name| ColumnName::Name(name);
    Column, |column| ColumnName::Place(column);
    Object, |object| ColumnName::Object(object);
    Class, |class| ColumnName::Class(class);
    Mu, |mu| ColumnName::Mu(mu);
}

/// A value that a condition compares cells with, of the type their column has: a whole number for a
/// column of `Float`s too, and a text for a word of an enum.
#[derive(Debug, Clone, PartialEq)]
pub enum Value<'a> {
    #[doc(hidden)]
    Number(i32, f64),
    Text(&'a str),
}

macro_rules! values {
    ($($ty:ty, $kind:literal, |$value:ident| $number:expr;)*) => {
        $(impl From<$ty> for Value<'_> {
            fn from($value: $ty) -> Self {
                Value::Number($kind, $number)
            }
        })*
    };
}

// The kinds as crabsim's interface numbers them.
values! {
    i64, 1, |value| value as f64;
    i32, 1, |value| f64::from(value);
    f64, 2, |value| value;
    bool, 3, |value| f64::from(u8::from(value));
    Time, 4, |value| value.0 as f64;
    Length, 5, |value| value.0;
    Speed, 6, |value| value.0;
    Share, 7, |value| value.0;
    Angle, 8, |value| value.0;
    Object, 9, |value| f64::from(value.0);
    Class, 10, |value| f64::from(value.0);
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(text: &'a str) -> Value<'a> {
        Value::Text(text)
    }
}

impl<'a> From<&'a String> for Value<'a> {
    fn from(text: &'a String) -> Value<'a> {
        Value::Text(text)
    }
}

/// A column of a condition, for a comparison to follow: `column("Due").below(now())`.
pub fn column<'a>(name: impl Into<ColumnName<'a>>) -> ColumnTest<'a> {
    ColumnTest(name.into())
}

/// The value of a [`List`]'s row, for a comparison to follow: `value().above(3)`.
pub fn value() -> ColumnTest<'static> {
    column(Column(0))
}

/// A column a comparison is still to be made of. An empty cell matches `is_empty` alone.
#[derive(Debug, Clone, PartialEq)]
#[must_use = "it compares nothing yet: go on with `is`, `below` and the like"]
pub struct ColumnTest<'a>(ColumnName<'a>);

macro_rules! comparisons {
    ($($(#[$meta:meta])* $name:ident, $op:literal;)*) => {
        $($(#[$meta])*
        pub fn $name(self, value: impl Into<Value<'a>>) -> Condition<'a> {
            self.compared($op, Some(value.into()))
        })*
    };
}

impl<'a> ColumnTest<'a> {
    // The comparisons as crabsim's interface numbers them.
    comparisons! {
        /// The cell has this value. A class matches itself alone, not those derived from it.
        is, 0;
        is_not, 1;
        /// Texts go by the alphabet, and an enum by the order of its words.
        below, 2;
        at_most, 3;
        above, 4;
        at_least, 5;
    }

    /// The text in the cell holds this one, in the same case.
    pub fn contains(self, text: &'a str) -> Condition<'a> {
        self.compared(6, Some(Value::Text(text)))
    }

    pub fn is_empty(self) -> Condition<'a> {
        self.compared(7, None)
    }

    fn compared(self, op: i32, with: Option<Value<'a>>) -> Condition<'a> {
        Condition { first: Part::Test(Test { column: self.0, op, with }), rest: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Test<'a> {
    column: ColumnName<'a>,
    op: i32,
    with: Option<Value<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Part<'a> {
    Test(Test<'a>),
    /// Joins the two before it.
    Join(i32),
}

/// What rows [`Table::find`] and its like look for: comparisons of columns with values, joined by
/// `and` and `or`, each joining all that stands before it with what it is given.
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a condition finds nothing by itself: give it to a table's `find`"]
pub struct Condition<'a> {
    /// The first apart, so that a single comparison takes no memory.
    first: Part<'a>,
    rest: Vec<Part<'a>>,
}

impl<'a> Condition<'a> {
    /// Both hold.
    pub fn and(self, other: Condition<'a>) -> Condition<'a> {
        self.join(other, 8)
    }

    /// Either holds, or both.
    pub fn or(self, other: Condition<'a>) -> Condition<'a> {
        self.join(other, 9)
    }

    fn join(mut self, other: Condition<'a>, op: i32) -> Condition<'a> {
        self.rest.reserve(other.rest.len() + 2);
        self.rest.push(other.first);
        self.rest.extend(other.rest);
        self.rest.push(Part::Join(op));
        self
    }

    /// Passes it on as terms for this table.
    fn passed<R>(&self, table: Table, pass: impl FnOnce(&[sys::Term<'_>]) -> R) -> Result<R, TableError> {
        if self.rest.is_empty() {
            return Ok(pass(&[self.first.term(table)?]));
        }
        let terms = std::iter::once(&self.first).chain(&self.rest).map(|part| part.term(table)).collect::<Result<Vec<_>, _>>()?;
        Ok(pass(&terms))
    }
}

impl<'a> Part<'a> {
    fn term(&self, table: Table) -> Result<sys::Term<'a>, TableError> {
        let Test { column, op, with } = match self {
            Part::Test(test) => test,
            Part::Join(op) => return Ok(sys::Term::join(*op)),
        };
        let (kind, value, text) = match *with {
            None => (0, 0.0, ""),
            Some(Value::Number(kind, number)) => (kind, number, ""),
            Some(Value::Text(text)) => (11, 0.0, text),
        };
        Ok(sys::Term { op: *op, kind, column: column.find(table)?, text, value })
    }
}

// ---------- Sorting ----------

/// A column to sort by, forwards or backwards.
#[derive(Debug, Clone, PartialEq)]
pub struct SortKey<'a> {
    column: ColumnName<'a>,
    descending: bool,
}

impl<'a> SortKey<'a> {
    fn term(&self, table: Table) -> Result<sys::Term<'a>, TableError> {
        Ok(sys::Term { column: self.column.find(table)?, ..sys::Term::join(if self.descending { 11 } else { 10 }) })
    }
}

/// The least first, as a column's name alone sorts.
pub fn ascending<'a>(column: impl Into<ColumnName<'a>>) -> SortKey<'a> {
    SortKey { column: column.into(), descending: false }
}

/// The most first.
pub fn descending<'a>(column: impl Into<ColumnName<'a>>) -> SortKey<'a> {
    SortKey { column: column.into(), descending: true }
}

/// What [`Table::sort`] sorts by: a column, as its name or an [`ascending`] or [`descending`] one,
/// or a list of either.
pub trait Sorting<'a> {
    #[doc(hidden)]
    fn keys(self) -> Vec<SortKey<'a>>;
}

impl<'a> Sorting<'a> for SortKey<'a> {
    fn keys(self) -> Vec<SortKey<'a>> {
        vec![self]
    }
}

impl<'a, K: Into<SortKey<'a>>, const N: usize> Sorting<'a> for [K; N] {
    fn keys(self) -> Vec<SortKey<'a>> {
        self.into_iter().map(K::into).collect()
    }
}

impl<'a, K: Into<SortKey<'a>>> Sorting<'a> for Vec<K> {
    fn keys(self) -> Vec<SortKey<'a>> {
        self.into_iter().map(K::into).collect()
    }
}

// ---------- Several rows ----------

/// Which rows [`Table::delete_rows`] deletes: a range of places, or a list of what finds a row.
pub trait Rows {
    #[doc(hidden)]
    fn delete(self, table: Table) -> Result<(), TableError>;
}

macro_rules! ranges {
    ($($ty:ty, |$range:ident| $from:expr, $to:expr;)*) => {
        $(impl Rows for $ty {
            fn delete(self, table: Table) -> Result<(), TableError> {
                let $range = self;
                done(sys::delete_range(table.n(), $from, $to))
            }
        })*
    };
}

ranges! {
    std::ops::Range<Row>, |range| range.start.0 as i32, range.end.0 as i32;
    std::ops::RangeInclusive<Row>, |range| range.start().0 as i32, range.end().0 as i32 + 1;
    std::ops::RangeTo<Row>, |range| 0, range.end.0 as i32;
    std::ops::RangeToInclusive<Row>, |range| 0, range.end.0 as i32 + 1;
    std::ops::RangeFrom<Row>, |range| range.start.0 as i32, -1;
}

fn delete_each(table: Table, rows: impl Iterator<Item = impl RowKey>) -> Result<(), TableError> {
    let rows = rows.map(|row| table.its_row(row).map(|row| row.0)).collect::<Result<Vec<u32>, _>>()?;
    done(sys::delete_rows(table.n(), &rows))
}

impl<K: RowKey> Rows for Vec<K> {
    fn delete(self, table: Table) -> Result<(), TableError> {
        delete_each(table, self.into_iter())
    }
}

impl<K: RowKey, const N: usize> Rows for [K; N] {
    fn delete(self, table: Table) -> Result<(), TableError> {
        delete_each(table, self.into_iter())
    }
}

impl<K: RowKey + Clone> Rows for &[K] {
    fn delete(self, table: Table) -> Result<(), TableError> {
        delete_each(table, self.iter().cloned())
    }
}

impl<K: RowKey + Clone> Rows for &Vec<K> {
    fn delete(self, table: Table) -> Result<(), TableError> {
        self.as_slice().delete(table)
    }
}

/// A row that was read and deleted ([`Table::take_first`]).
#[derive(Debug, Clone, PartialEq)]
pub struct TakenRow {
    table: Table,
    cells: Vec<f64>,
}

impl TakenRow {
    /// The cell in this column, read as its type, `None` where it is empty or there is no such column.
    pub fn get<T: AttributeValue>(&self, column: impl ColumnKey) -> Option<T> {
        let column = column.column(self.table)?;
        read(*self.cells.get(column.0 as usize)?)
    }
}

// ---------- Lists ----------

/// A list, a table of one column whose rows go by their places: a table's functions, without naming
/// a column. An own attribute or a cell of the type `List` is read as one, and [`Table::list`] takes a
/// table for one. A condition is on its [`value`].
///
/// ```ignore
/// let waiting: List = call.this().value("waiting").expect("it has one");
/// waiting.append(mu_number)?;
/// let late = waiting.count(value().below(100))?;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct List(pub Table);

impl Table {
    /// The table as a list, by its first column.
    pub fn list(self) -> List {
        List(self)
    }
}

impl List {
    const VALUE: Column = Column(0);

    pub fn table(self) -> Table {
        self.0
    }

    pub fn len(self) -> usize {
        self.0.rows()
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub fn get<T: AttributeValue>(self, row: Row) -> Option<T> {
        self.0.get(List::VALUE, row)
    }

    /// Every value, in order.
    pub fn read<T: AttributeValue>(self) -> Vec<Option<T>> {
        self.0.read_column(List::VALUE)
    }

    pub fn set(self, row: Row, value: impl Into<Cell>) -> Result<(), TableError> {
        self.0.set(List::VALUE, row, value)
    }

    pub fn append(self, value: impl Into<Cell>) -> Result<(), TableError> {
        self.0.append([value.into()])
    }

    pub fn append_rows<V: Into<Cell>>(self, values: impl IntoIterator<Item = V>) -> Result<(), TableError> {
        self.0.append_rows(values.into_iter().map(|value| [value.into()]))
    }

    pub fn insert_rows<V: Into<Cell>>(self, at: Row, values: impl IntoIterator<Item = V>) -> Result<(), TableError> {
        self.0.insert_rows(at, values.into_iter().map(|value| [value.into()]))
    }

    /// Appends the values of another list.
    pub fn copy_rows(self, from: List) -> Result<(), TableError> {
        self.0.copy_rows(from.0)
    }

    pub fn delete(self, row: Row) -> Result<(), TableError> {
        self.0.delete(row)
    }

    pub fn delete_rows(self, which: impl Rows) -> Result<(), TableError> {
        self.0.delete_rows(which)
    }

    pub fn clear(self) -> Result<(), TableError> {
        self.0.clear()
    }

    pub fn restore(self) -> Result<(), TableError> {
        self.0.restore()
    }

    /// As [`Table::read_csv`], a file of one value a line, without a heading.
    pub fn read_csv<'f>(self, file: impl Into<Option<&'f str>>) -> Result<(), TableError> {
        self.0.read_csv(file)
    }

    pub fn write_csv<'f>(self, file: impl Into<Option<&'f str>>) -> Result<(), TableError> {
        self.0.write_csv(file)
    }

    /// The first value, deleted: `None` where there is none, or where it was empty.
    pub fn take_first<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        Ok(self.0.take_first()?.and_then(|row| row.get(List::VALUE)))
    }

    pub fn take_last<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        Ok(self.0.take_last()?.and_then(|row| row.get(List::VALUE)))
    }

    pub fn find(self, condition: Condition<'_>) -> Result<Option<Row>, TableError> {
        self.0.find(condition)
    }

    pub fn find_from(self, row: Row, condition: Condition<'_>) -> Result<Option<Row>, TableError> {
        self.0.find_from(row, condition)
    }

    pub fn find_all(self, condition: Condition<'_>) -> Result<Vec<Row>, TableError> {
        self.0.find_all(condition)
    }

    pub fn count(self, condition: Condition<'_>) -> Result<usize, TableError> {
        self.0.count(condition)
    }

    /// The least first.
    pub fn sort(self) -> Result<(), TableError> {
        self.0.sort(ascending(List::VALUE))
    }

    /// The most first.
    pub fn sort_descending(self) -> Result<(), TableError> {
        self.0.sort(descending(List::VALUE))
    }

    pub fn sum<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        self.0.sum(List::VALUE)
    }

    pub fn min<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        self.0.min(List::VALUE)
    }

    pub fn max<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        self.0.max(List::VALUE)
    }

    pub fn mean<T: AttributeValue>(self) -> Result<Option<T>, TableError> {
        self.0.mean(List::VALUE)
    }
}
