//! Reading a table's cell in a when/then line or as a process time (ADR 0044): `Cycle times[this,
//! mu.class]`, the column first, then the row. The table is a Table or List of the model or an
//! attribute of the user's own of an object, `this.times[…]` or `Weld 1.times[…]`; a cell that is a
//! table itself is read on with another pair, `Plans[Steps, mu.class][Time, #2]`; and a list has a
//! place alone, `Limits[#3]`.
//!
//! A column is found by its heading and a row by its entry in the row index: a name as it is written
//! there, `this`, the MU's class (`mu.class`, or the nearest class above it that has one), or the
//! value of an attribute of the MU or an object, `mu.variant` or `this.program`. `#2` is the second
//! column or row.
//!
//! A cell the model alone knows a line reads is looked for before the run, and a missing or empty
//! one is a problem. Only the run knows which one an attribute's value finds.

use crate::tables::{entry_key, Columns, Heading, TableColumn, TableSpot};
use crate::shapes::{Shapes, What};
use crate::types::with_article;
use crate::{Model, OwnValue};
use crabsim::tables::{ColumnAt, HeadedBy, RowAt, TableAt};
use crabsim::Type;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// A cell a line reads, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    /// A table's name, or `<object>.<attribute>`, the object `this` for the one deciding.
    pub table: String,
    /// The cell, then the cell of the table in it and so on.
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// None for a list's place.
    pub column: Option<Entry>,
    pub row: Entry,
}

/// What a column or a row is found by.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// Its place, from 1.
    Number(u32),
    /// `this`, `mu.class`, an attribute's value or the heading or entry itself, as the table says.
    Written(String),
}

impl Entry {
    fn parse(text: &str) -> Result<Entry, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("names no column or row".into());
        }
        match text.strip_prefix('#') {
            None => Ok(Entry::Written(text.to_string())),
            Some(number) => match number.trim().parse() {
                Ok(number @ 1..) => Ok(Entry::Number(number)),
                _ => Err(format!("`{text}` is no place, which is counted from 1, such as `#2`")),
            },
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Entry::Number(number) => format!("#{number}"),
            Entry::Written(text) => text.clone(),
        }
    }
}

impl Lookup {
    /// Reads a lookup, `None` for a text that isn't one: it ends in brackets behind a table's name.
    pub fn parse(text: &str) -> Option<Result<Lookup, String>> {
        let whole = text.trim();
        let mut rest = whole;
        let mut cells = Vec::new();
        while let Some(before) = rest.strip_suffix(']') {
            let (table, inside) = before.rsplit_once('[')?;
            cells.push(inside);
            rest = table.trim_end();
        }
        if cells.is_empty() || rest.is_empty() {
            return None;
        }
        let cell = |inside: &str| {
            let said = |message: String| format!("`{whole}` {message}: write a cell as `<table>[<column>, <row>]`, such as `Cycle times[this, mu.class]`");
            match inside.split(',').collect::<Vec<_>>()[..] {
                [row] => Ok(Cell { column: None, row: Entry::parse(row).map_err(said)? }),
                [column, row] => Ok(Cell { column: Some(Entry::parse(column).map_err(said)?), row: Entry::parse(row).map_err(said)? }),
                _ => Err(said("has more than a column and a row between its brackets".into())),
            }
        };
        Some(cells.into_iter().rev().map(cell).collect::<Result<_, _>>().map(|cells| Lookup { table: rest.to_string(), cells }))
    }

    /// The lookup in its one form.
    pub fn text(&self) -> String {
        let cell = |cell: &Cell| match &cell.column {
            Some(column) => format!("[{}, {}]", column.text(), cell.row.text()),
            None => format!("[{}]", cell.row.text()),
        };
        format!("{}{}", self.table, self.cells.iter().map(cell).collect::<String>())
    }

    /// The entries it finds rows by as written, which are texts where the row index holds texts.
    pub(crate) fn rows_written(&self) -> Vec<String> {
        self.cells.iter().filter_map(|cell| if let Entry::Written(text) = &cell.row { Some(text.clone()) } else { None }).collect()
    }

    /// Whether the cell it reads depends on the MU's class.
    fn by_class(&self) -> bool {
        self.cells.iter().any(|cell| [cell.column.as_ref(), Some(&cell.row)].into_iter().flatten().any(|entry| *entry == Entry::Written("mu.class".into())))
    }
}

// ---------- Against the model ----------

/// A table's columns and rows with where each is, worked out once for every line that reads it.
struct Indexed {
    columns: Columns,
    rows: Arc<[Option<OwnValue>]>,
    list: bool,
    headings: HashMap<String, usize>,
    /// By the row index's entries, for the first line that asks for one.
    entries: OnceCell<HashMap<String, usize>>,
}

impl Indexed {
    fn new(columns: Columns, rows: Arc<[Option<OwnValue>]>, list: bool) -> Indexed {
        let headings = columns.columns.iter().enumerate().map(|(place, column)| (column.heading.text().to_string(), place)).collect();
        Indexed { columns, rows, list, headings, entries: OnceCell::new() }
    }

    fn cell(&self, column: usize, row: usize) -> Option<&OwnValue> {
        match self.rows.get(row)? {
            value if self.list => value.as_ref(),
            Some(OwnValue::List(cells)) => cells.get(column)?.as_ref(),
            _ => None,
        }
    }

    fn row_of(&self, entry: &OwnValue) -> Option<usize> {
        let index = self.columns.index()?;
        let entries = self.entries.get_or_init(|| (0..self.rows.len()).filter_map(|row| Some((entry_key(self.cell(index, row)?), row))).collect());
        entries.get(&entry_key(entry)).copied()
    }

    /// The column of the class or the nearest above it that has one.
    fn column_of_class(&self, classes: &[String]) -> Option<usize> {
        classes.iter().find_map(|class| self.headings.get(class).copied().filter(|&at| matches!(self.columns.columns[at].heading, Heading::Class(_))))
    }

    fn row_of_class(&self, classes: &[String]) -> Option<usize> {
        classes.iter().find_map(|class| self.row_of(&OwnValue::Text(class.clone())))
    }
}

/// What lines are held against, worked out once for all of a model's lines.
pub(crate) struct Facts<'m> {
    pub model: &'m Model,
    attributes: OnceCell<crate::AttributeTable>,
    tables: RefCell<HashMap<TableSpot, Option<Rc<Indexed>>>>,
    names: OnceCell<HashMap<&'m str, usize>>,
    arriving: OnceCell<Vec<Vec<Arriving>>>,
    has_code: OnceCell<bool>,
}

/// An MU class whose MUs come to an object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Arriving {
    pub class: String,
    /// Whether they surely do and are worked on for the object's own time: nothing on their way
    /// decides where they go but turns, and they follow no work plan, whose steps may give times.
    pub surely: bool,
}

/// The model's tables and classes in a run, for lookups ready to run.
pub(crate) struct Built<'a> {
    pub tables: &'a HashMap<TableSpot, crabsim::TableId>,
    pub classes: &'a crabsim::ClassTree,
    /// The lookups made so far, each its number.
    pub lookups: &'a RefCell<Vec<crabsim::Lookup>>,
}

/// How a lookup finds a column, held against its table.
enum Column {
    At(usize),
    MuClass,
    Of(crabsim::tables::Value, HeadedBy),
}

enum Row {
    Number(u32),
    /// An entry of the row index, whose type is this.
    Entry(OwnValue, Type),
    MuClass,
    Of(crabsim::tables::Value),
}

/// A lookup held against the model: what a run needs, and what comes out.
pub(crate) struct Found {
    pub kind: Type,
    /// The columns of a table that comes out.
    inner: Option<Columns>,
    place: TableSpot,
    cells: Vec<(Column, Row)>,
}

/// A cell a line reads that isn't there, or is empty.
pub(crate) struct Missing {
    /// Whether the line surely reads it: `false` when only some MUs that may never come would.
    pub surely: bool,
    pub message: String,
}

impl<'m> Facts<'m> {
    pub fn new(model: &'m Model) -> Facts<'m> {
        Facts { model, attributes: OnceCell::new(), tables: RefCell::default(), names: OnceCell::new(), arriving: OnceCell::new(), has_code: OnceCell::new() }
    }

    pub fn attributes(&self) -> &crate::AttributeTable {
        self.attributes.get_or_init(|| self.model.attribute_table())
    }

    pub fn instance(&self, name: &str) -> Option<usize> {
        let names = self.names.get_or_init(|| {
            let mut names = HashMap::with_capacity(self.model.instances.len());
            for (index, instance) in self.model.instances.iter().enumerate() {
                names.entry(instance.name.as_str()).or_insert(index);
            }
            names
        });
        names.get(name).copied()
    }

    fn table(&self, place: &TableSpot) -> Option<Rc<Indexed>> {
        self.tables.borrow_mut().entry(place.clone()).or_insert_with(|| self.model.table_at(place).map(|(columns, rows, list)| Rc::new(Indexed::new(columns, rows, list)))).clone()
    }

    /// Where the table called `text` in a line of the instance `this` stands, or why there is none.
    fn place(&self, text: &str, this: usize) -> Result<TableSpot, String> {
        let is_table = |index: usize| self.model.is_table_class(&self.model.instances[index].class);
        let instance = self.instance(text);
        if let Some(index) = instance.filter(|&index| is_table(index)) {
            return Ok(TableSpot::Object(index));
        }
        if let Some((object, attribute)) = text.rsplit_once('.')
            && let Some(index) = if object == "this" { Some(this) } else { self.instance(object) }
        {
            let resolved = self.model.resolve(index).ok_or_else(|| format!("`{object}` has a class that isn't sound"))?;
            return match resolved.own(attribute) {
                Some(own) if matches!(own.kind, Type::Table | Type::List(_)) => Ok(TableSpot::Own { object: index, attribute: attribute.to_string() }),
                Some(own) => Err(format!("`{text}` is {}, not a Table or a List", with_article(&own.kind))),
                None => {
                    let guess = crate::suggest::did_you_mean(attribute, resolved.own.iter().filter(|own| matches!(own.kind, Type::Table | Type::List(_))).map(|own| own.name.as_str()));
                    Err(format!("`{}` has no attribute of its own `{attribute}`{guess}: a class declares one in `own_attributes`", self.model.instances[index].name))
                }
            };
        }
        match instance {
            Some(index) => Err(format!("`{text}` is of class `{}`, which is no table", self.model.instances[index].class)),
            None => {
                let tables = self.model.instances.iter().filter(|instance| self.model.is_table_class(&instance.class)).map(|instance| instance.name.as_str());
                Err(format!("there is no table `{text}`{}", crate::suggest::did_you_mean(text, tables)))
            }
        }
    }

    /// Whether `text` ends as a lookup does and names a table of the model: a text that merely looks
    /// like one is no lookup.
    pub fn is_lookup(&self, text: &str, this: usize) -> bool {
        matches!(Lookup::parse(text), Some(Ok(lookup)) if self.place(&lookup.table, this).is_ok())
    }

    /// The attribute `text` reads, `mu.<attribute>`, `this.<attribute>` or `<object>.<attribute>`, if
    /// it is one of the model's.
    fn value_of(&self, text: &str, this: usize) -> Option<Result<(crabsim::tables::Value, Type), String>> {
        use crabsim::tables::Value;
        let (object, name) = text.rsplit_once('.').filter(|(_, name)| crate::rules::is_name(name))?;
        let table = self.attributes();
        let declared = table.id(name).zip(table.kind(name));
        if object == "mu" {
            return Some(match declared.filter(|_| self.model.mus_have(name)) {
                Some((id, kind)) => Ok((Value::Mu(id), kind.clone())),
                None => Err(format!("no MU class has an attribute `{name}`{}", crate::suggest::did_you_mean(name, table.names.iter().map(String::as_str).filter(|name| self.model.mus_have(name)).chain(["class"])))),
            });
        }
        let index = if object == "this" { this } else { self.instance(object)? };
        let resolved = self.model.resolve(index)?;
        match (resolved.own(name), declared) {
            (Some(own), Some((id, _))) => Some(Ok((Value::Object { object: index as u32, attribute: id }, own.kind.clone()))),
            _ if object == "this" => Some(Err(format!("`{}` has no attribute of its own `{name}`{}: a class declares one in `own_attributes`", self.model.instances[index].name, crate::suggest::did_you_mean(name, resolved.own.iter().map(|own| own.name.as_str()))))),
            _ => None,
        }
    }

    /// Holds a lookup in a line of the instance `this` against the model, or says why it can't be
    /// read.
    pub fn find(&self, lookup: &Lookup, this: usize) -> Result<Found, String> {
        let place = self.place(&lookup.table, this)?;
        let table = self.table(&place).ok_or_else(|| format!("the table `{}` isn't sound", lookup.table))?;
        let mut found = Found { kind: Type::Table, inner: Some(table.columns.clone()), place, cells: Vec::new() };
        let mut table = Some(table);
        let mut read = lookup.table.clone();
        for cell in &lookup.cells {
            let Some(columns) = found.inner.take() else {
                return Err(format!("`{read}` is {}, which has no cells", with_article(&found.kind)));
            };
            // The rows of a table in a cell differ by the cell, their columns don't.
            let indexed = table.take().unwrap_or_else(|| Rc::new(Indexed::new(columns, [].into(), matches!(found.kind, Type::List(_)))));
            let columns = &indexed.columns;
            let (column, its) = self.column(cell, &indexed, this, &read)?;
            let row = self.row(&cell.row, &indexed, this, &read)?;
            read = Lookup { table: read, cells: vec![cell.clone()] }.text();
            found.kind = its.kind.clone();
            found.inner = columns.columns.iter().position(|column| std::ptr::eq(column, its)).and_then(|at| columns.inside(at));
            found.cells.push((column, row));
        }
        Ok(found)
    }

    /// How a lookup's column is found, and one that it may be, whose type is every one's.
    fn column<'t>(&self, cell: &Cell, table: &'t Indexed, this: usize, read: &str) -> Result<(Column, &'t TableColumn), String> {
        let columns = &table.columns.columns;
        let entry = match (&cell.column, table.list) {
            (None, true) => return Ok((Column::At(0), &columns[0])),
            (Some(_), true) => return Err(format!("`{read}` is a list, whose values are read by their places alone, such as `{read}[#1]`")),
            (None, false) => return Err(format!("`{read}` is a table, whose cells are read by column and row, such as `{read}[{}, #1]`", columns.first().map_or("#1", |column| column.heading.text()))),
            (Some(entry), false) => entry,
        };
        let one_kind = |its: Vec<usize>, what: &str| -> Result<&'t TableColumn, String> {
            let Some((&first, others)) = its.split_first() else { return Err(format!("`{read}` has no column headed by {what}, which `{}` looks for", entry.text())) };
            match others.iter().find(|&&other| columns[other].kind != columns[first].kind || columns[other].inner != columns[first].inner) {
                Some(&other) => Err(format!("`{}` may find any column of `{read}` headed by {what}, and these hold different types: `{}` {}, `{}` {}", entry.text(), columns[first].heading.text(), with_article(&columns[first].kind), columns[other].heading.text(), with_article(&columns[other].kind))),
                None => Ok(&columns[first]),
            }
        };
        let headed = |is: fn(&Heading) -> bool| columns.iter().enumerate().filter(|(_, column)| is(&column.heading)).map(|(at, _)| at).collect::<Vec<_>>();
        let at = |at: usize| Ok((Column::At(at), &columns[at]));
        match entry {
            Entry::Number(number) => match columns.get(*number as usize - 1) {
                Some(_) => at(*number as usize - 1),
                None => Err(format!("`{read}` has {} columns, no column #{number}", columns.len())),
            },
            Entry::Written(text) if text == "this" => {
                let name = &self.model.instances[this].name;
                let found = table.headings.get(name).copied().filter(|&place| matches!(columns[place].heading, Heading::Object(_)));
                found.map_or_else(|| Err(format!("`{read}` has no column headed by the object `{name}`, which `this` is")), at)
            }
            Entry::Written(text) if text == "mu.class" => Ok((Column::MuClass, one_kind(headed(|heading| matches!(heading, Heading::Class(_))), "a class")?)),
            Entry::Written(text) => {
                if let Some(&place) = table.headings.get(text) {
                    return at(place);
                }
                match self.value_of(text, this) {
                    Some(value) => {
                        let (value, kind) = value?;
                        match kind {
                            Type::Object(_) => Ok((Column::Of(value, HeadedBy::Object), one_kind(headed(|heading| matches!(heading, Heading::Object(_))), "an object")?)),
                            Type::String | Type::Enum(_) => Ok((Column::Of(value, HeadedBy::Name), one_kind(headed(|heading| matches!(heading, Heading::Name(_))), "a name")?)),
                            kind => Err(format!("`{text}` is {}, and a column is found by a String, an enum or an Object", with_article(&kind))),
                        }
                    }
                    None => Err(format!("`{read}` has no column `{text}`{}", crate::suggest::did_you_mean(text, columns.iter().map(|column| column.heading.text())))),
                }
            }
        }
    }

    fn row(&self, entry: &Entry, table: &Indexed, this: usize, read: &str) -> Result<Row, String> {
        let text = match entry {
            Entry::Number(number) => return Ok(Row::Number(number - 1)),
            Entry::Written(text) => text,
        };
        let Some(index) = table.columns.index().map(|at| &table.columns.columns[at]) else {
            let what = if table.list { "is a list" } else { "has no row index" };
            return Err(format!("`{read}` {what}, so `{text}` finds no row of it: read one by its place, such as `#1`"));
        };
        let heading = index.heading.text();
        let unlike = |kind: &str| Err(format!("`{text}` is {kind}, and the entries of `{read}`'s row index `{heading}` are of type {}", index.kind));
        if text == "mu.class" {
            return if matches!(index.kind, Type::Class(_)) { Ok(Row::MuClass) } else { unlike("a class") };
        }
        if text == "this" {
            let name = &self.model.instances[this].name;
            return match &index.kind {
                Type::Object(_) => Ok(Row::Entry(OwnValue::Text(name.clone()), index.kind.clone())),
                _ => unlike("an object"),
            };
        }
        let written = match &index.kind {
            Type::Int | Type::Float => text.parse().ok().map(OwnValue::Number).filter(|value| value.fits(&index.kind)),
            Type::Bool => text.parse().ok().map(OwnValue::Bool),
            kind => crate::coerce(&OwnValue::Text(text.clone()), kind),
        };
        // An entry the table has goes before an attribute's value of the same text.
        if let Some(entry) = written.clone().filter(|entry| table.row_of(entry).is_some()) {
            return Ok(Row::Entry(entry, index.kind.clone()));
        }
        match self.value_of(text, this) {
            Some(value) => {
                let (value, kind) = value?;
                if crate::rules::comparable(&kind, &index.kind) || matches!((&kind, &index.kind), (Type::String, Type::Enum(_)) | (Type::Enum(_), Type::String)) {
                    Ok(Row::Of(value))
                } else {
                    unlike(&with_article(&kind))
                }
            }
            None => match written {
                Some(entry) => match self.model.unfit_value(&entry, &index.kind) {
                    Some(message) => Err(format!("`{read}`'s row index `{heading}`: {message}")),
                    None => Ok(Row::Entry(entry, index.kind.clone())),
                },
                None => unlike("no value of its type"),
            },
        }
    }

    /// The MU class with those above it, up to the built-in one.
    fn upwards(&self, class: &str) -> Vec<String> {
        let mut classes = Vec::new();
        if let Some((chain, built_in)) = self.model.chain(class) {
            classes.extend(chain.iter().map(|class| class.name.clone()));
            classes.push(built_in.to_string());
        }
        classes
    }

    /// The cells `found` reads that aren't there or are empty, for an MU of each class of `arriving`:
    /// none where the run alone knows which is read.
    pub fn missing(&self, lookup: &Lookup, found: &Found, arriving: &[Arriving]) -> Vec<Missing> {
        let mut missing = Vec::new();
        if let TableSpot::Object(index) = found.place
            && self.model.resolve(index).and_then(|resolved| resolved.attributes.rows).is_some_and(|rows| rows.unread())
        {
            return missing;
        }
        if !lookup.by_class() {
            missing.extend(self.cell_for(lookup, found, None).err().map(|message| Missing { surely: true, message }));
        }
        for arriving in arriving.iter().filter(|_| lookup.by_class()) {
            missing.extend(self.cell_for(lookup, found, Some(&arriving.class)).err().map(|message| Missing { surely: arriving.surely, message: format!("for an MU of class `{}`: {message}", arriving.class) }));
        }
        // Code may give the table the row before a line reads it.
        if self.has_code() {
            missing.iter_mut().for_each(|missing| missing.surely = false);
        }
        missing
    }

    pub fn has_code(&self) -> bool {
        *self.has_code.get_or_init(|| self.model.has_code())
    }

    /// The cell `found` reads for an MU of `class`, or for any with none, `None` where the run alone
    /// knows which, or that it isn't there or is empty.
    fn cell_for(&self, lookup: &Lookup, found: &Found, class: Option<&str>) -> Result<Option<OwnValue>, String> {
        let classes = class.map_or_else(Vec::new, |class| self.upwards(class));
        let Some(mut table) = self.table(&found.place) else { return Ok(None) };
        let mut held = None;
        for (place, (column, row)) in found.cells.iter().enumerate() {
            let read = || Lookup { table: lookup.table.clone(), cells: lookup.cells[..place].to_vec() }.text();
            let at = match column {
                Column::At(at) => *at,
                Column::MuClass => table.column_of_class(&classes).ok_or_else(|| format!("`{}` has no column for the class or one above it", read()))?,
                Column::Of(..) => return Ok(None),
            };
            let no_row = |what: String| format!("`{}` has no row {what}", read());
            let row = match row {
                Row::Number(row) if (*row as usize) < table.rows.len() => *row as usize,
                Row::Number(row) => return Err(no_row(format!("#{}: it has {}", row + 1, table.rows.len()))),
                Row::Entry(entry, _) => table.row_of(entry).or_else(|| self.above(entry, &table)).ok_or_else(|| no_row(format!("`{}`", entry.written())))?,
                Row::MuClass => table.row_of_class(&classes).ok_or_else(|| no_row("for the class or one above it".into()))?,
                Row::Of(_) => return Ok(None),
            };
            let Some(value) = table.cell(at, row).cloned() else {
                let cell = Lookup { table: read(), cells: vec![lookup.cells[place].clone()] }.text();
                return Err(format!("the cell `{cell}` is empty"));
            };
            if let (OwnValue::List(rows), Some(columns)) = (&value, table.columns.inside(at)) {
                let list = columns.is_list();
                table = Rc::new(Indexed::new(columns, rows.clone(), list));
            }
            held = Some(value);
        }
        Ok(held)
    }

    /// The time a lookup in a line of the instance `this` gives an MU of `class`, `None` where the run
    /// alone knows it.
    pub fn time_for(&self, lookup: &Lookup, this: usize, class: Option<&str>) -> Option<crabsim::SimTime> {
        let found = self.find(lookup, this).ok().filter(|_| !self.has_code() && (class.is_some() || !lookup.by_class()))?;
        match crate::coerce(&self.cell_for(lookup, &found, class).ok()??, &Type::Time)? {
            OwnValue::Time(time) => Some(time),
            _ => None,
        }
    }

    /// The row of the nearest class above the one `entry` names that has one.
    fn above(&self, entry: &OwnValue, table: &Indexed) -> Option<usize> {
        let (OwnValue::Text(class), Some(Type::Class(_))) = (entry, table.columns.index().map(|at| &table.columns.columns[at].kind)) else { return None };
        table.row_of_class(&self.upwards(class))
    }

    /// The number of the lookup in a run, for `Operand::Cell` and `LineTime::Cell`.
    pub fn build(&self, found: &Found, built: &Built<'_>) -> crabsim::LookupId {
        let mut table = TableAt::Table(built.tables[&found.place]);
        let mut indexed = self.table(&found.place);
        let mut id = 0;
        for (column, row) in &found.cells {
            let column = match column {
                Column::At(place) => ColumnAt::Place(*place as u32),
                Column::MuClass => ColumnAt::MuClass,
                Column::Of(value, by) => ColumnAt::Of(*value, *by),
            };
            let row = match row {
                Row::Number(row) => RowAt::Place(*row),
                Row::MuClass => RowAt::MuClass,
                Row::Of(value) => RowAt::Of(*value),
                Row::Entry(entry, kind) => {
                    // A class without a row of its own is found by the nearest above it.
                    let above = indexed.take().filter(|table| table.row_of(entry).is_none()).and_then(|table| table.cell(table.columns.index()?, self.above(entry, &table)?).cloned());
                    RowAt::Entry(self.entry(above.as_ref().unwrap_or(entry), kind, built))
                }
            };
            indexed = None;
            let lookup = crabsim::Lookup { table, column, row };
            let mut lookups = built.lookups.borrow_mut();
            id = lookups.iter().position(|known| *known == lookup).unwrap_or_else(|| {
                lookups.push(lookup);
                lookups.len() - 1
            }) as crabsim::LookupId;
            table = TableAt::Cell(id);
        }
        id
    }

    /// An entry as a row index of type `kind` holds it in a run.
    fn entry(&self, entry: &OwnValue, kind: &Type, built: &Built<'_>) -> f64 {
        match (entry, kind) {
            (OwnValue::Text(text), Type::Object(_)) => self.instance(text).map_or(-1.0, |index| index as f64),
            (OwnValue::Text(text), Type::Class(_)) => built.classes.named(text).map_or(-1.0, f64::from),
            _ => self.attributes().engine_value(entry, kind),
        }
    }

    /// Every time a lookup held against the model may give, for an MU of any class: those in the
    /// columns it may find, in the row alone that it names. None where code or a table in a cell
    /// says.
    pub fn times(&self, lookup: &Lookup, this: usize) -> Option<Vec<crabsim::SimTime>> {
        let found = self.find(lookup, this).ok().filter(|_| !self.has_code())?;
        let (table, [(column, row)]) = (self.table(&found.place)?, &found.cells[..]) else { return None };
        let columns: Vec<usize> = match column {
            Column::At(at) => vec![*at],
            Column::MuClass | Column::Of(_, HeadedBy::Class) => (0..table.columns.columns.len()).filter(|&at| matches!(table.columns.columns[at].heading, Heading::Class(_))).collect(),
            Column::Of(_, HeadedBy::Object) => (0..table.columns.columns.len()).filter(|&at| matches!(table.columns.columns[at].heading, Heading::Object(_))).collect(),
            Column::Of(_, HeadedBy::Name) => (0..table.columns.columns.len()).filter(|&at| matches!(table.columns.columns[at].heading, Heading::Name(_))).collect(),
        };
        let rows = match row {
            Row::Number(row) => *row as usize..*row as usize + 1,
            Row::Entry(entry, _) => table.row_of(entry).or_else(|| self.above(entry, &table)).map_or(0..0, |row| row..row + 1),
            Row::MuClass | Row::Of(_) => 0..table.rows.len(),
        };
        let cells = columns.iter().flat_map(|&column| rows.clone().map(move |row| (column, row))).filter_map(|(column, row)| table.cell(column, row));
        Some(cells.filter_map(|value| if let Some(OwnValue::Time(time)) = crate::coerce(value, &Type::Time) { Some(time) } else { None }).collect())
    }

    /// The MU classes whose MUs may come to the instance at `index`, by the connections from the
    /// Sources making them.
    pub fn arriving(&self, index: usize) -> &[Arriving] {
        let model = self.model;
        let all = self.arriving.get_or_init(|| {
            let mut arriving: Vec<Vec<Arriving>> = vec![Vec::new(); model.instances.len()];
            let mut next: Vec<Vec<usize>> = vec![Vec::new(); model.instances.len()];
            for connection in &model.connections {
                if let (Some(from), Some(to)) = (self.instance(&connection.from), self.instance(&connection.to)) {
                    next[from].push(to);
                }
            }
            // Whether an object passes MUs on whoever they are, to every successor in turn.
            let turns: Vec<bool> = (0..model.instances.len())
                .map(|index| match model.resolve(index) {
                    Some(resolved) => !crate::joins(resolved.built_in) && resolved.built_in != "CrossConveyor" && (next[index].len() < 2 || matches!(resolved.attributes.distribution, None | Some(crate::DistributionStrategy::RoundRobin))),
                    None => false,
                })
                .collect();
            for source in 0..model.instances.len() {
                let Some(class) = model.source_mu_class(source) else { continue };
                let planned = model.work_plan_of(source).is_some_and(|plan| !plan.is_empty());
                // The way MUs surely go first, so that what it reaches is known to be reached so.
                for surely in [true, false] {
                    let mut seen = vec![false; model.instances.len()];
                    let mut open = vec![source];
                    while let Some(at) = open.pop() {
                        if surely && !turns[at] {
                            continue;
                        }
                        for &to in &next[at] {
                            if !std::mem::replace(&mut seen[to], true) {
                                open.push(to);
                                match arriving[to].iter_mut().find(|known| known.class == class) {
                                    Some(known) => known.surely |= surely && !planned,
                                    None => arriving[to].push(Arriving { class: class.clone(), surely: surely && !planned }),
                                }
                            }
                        }
                    }
                }
            }
            arriving
        });
        &all[index]
    }
}

// ---------- Renaming ----------

impl Lookup {
    fn columns<'s>(&self, shapes: &'s Shapes) -> Vec<&'s Columns> {
        match shapes.tables.get(&self.table) {
            Some(columns) => vec![columns],
            None => self.table.rsplit_once('.').and_then(|(_, attribute)| shapes.own.get(attribute)).into_iter().flatten().collect(),
        }
    }

    /// The types its cell may have, by the tables it may read.
    pub(crate) fn kinds(&self, shapes: &Shapes) -> Vec<Type> {
        let mut columns: Vec<Columns> = self.columns(shapes).into_iter().cloned().collect();
        let mut kinds = Vec::new();
        for cell in &self.cells {
            let its = |columns: &Columns| named(columns, cell.column.as_ref()).into_iter().map(|at| (columns.columns[at].kind.clone(), columns.inside(at))).collect::<Vec<_>>();
            let (found, inside): (Vec<Type>, Vec<Option<Columns>>) = columns.iter().flat_map(its).unzip();
            (kinds, columns) = (found, inside.into_iter().flatten().collect());
        }
        kinds
    }

    /// Renames `from`, an object, a class or a word of an enum, saying whether the lookup named it.
    pub(crate) fn rename(&mut self, from: &str, to: &str, what: What<'_>, shapes: &Shapes) -> bool {
        let mut columns: Vec<Columns> = self.columns(shapes).into_iter().cloned().collect();
        let mut changed = false;
        for cell in &mut self.cells {
            let mut entry = |entry: &mut Entry, names: bool| {
                let Entry::Written(text) = entry else { return };
                if text == from && names {
                    *text = to.to_string();
                    changed = true;
                } else if what == What::Object
                    && let Some((object, attribute)) = text.rsplit_once('.')
                    && object == from
                    && !columns.iter().any(|columns| columns.columns.iter().any(|column| column.heading.text() == text))
                {
                    *text = format!("{to}.{attribute}");
                    changed = true;
                }
            };
            let next = columns.iter().flat_map(|columns| named(columns, cell.column.as_ref()).into_iter().filter_map(|at| columns.inside(at))).collect();
            let index = columns.iter().any(|columns| columns.index().is_some_and(|at| what.is_in(&columns.columns[at].kind)));
            entry(&mut cell.row, index);
            if let Some(column) = &mut cell.column {
                let heads = columns.iter().any(|columns| columns.columns.iter().any(|column| what.heads(&column.heading) && [from, to].contains(&column.heading.text())));
                entry(column, heads);
            }
            columns = next;
        }
        if what == What::Object {
            if self.table == from {
                self.table = to.to_string();
                changed = true;
            } else if let Some((object, attribute)) = self.table.rsplit_once('.')
                && object == from
                && !shapes.tables.contains_key(&self.table)
            {
                self.table = format!("{to}.{attribute}");
                changed = true;
            }
        }
        changed
    }
}

/// The places of the columns a lookup's column may be: the one it names, and every one where only the
/// run knows which.
fn named(columns: &Columns, column: Option<&Entry>) -> Vec<usize> {
    let headed = |text: &str| columns.columns.iter().position(|column| column.heading.text() == text);
    match column {
        Some(Entry::Number(number)) => (*number as usize <= columns.columns.len()).then(|| *number as usize - 1).into_iter().collect(),
        Some(Entry::Written(text)) if let Some(at) = headed(text) => vec![at],
        _ => (0..columns.columns.len()).collect(),
    }
}
