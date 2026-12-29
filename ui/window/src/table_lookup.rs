//! The fields a process time from a table is given with (ADR 0044, spec issue 403, T12): the table,
//! and what finds its column and its row, `Cycle times[this, mu.class]`. Plain Rust with no egui
//! types, so it is tested without a window.

use crate::entry_rows::OwnField;
use crate::pick::{Entries, Entry};
use crate::tables::{self, count_words, Cell, Opened, Rows};
use crabsim_model::tables::{Columns, Heading};
use crabsim_model::{own_name, OwnValue, Type};
use std::sync::Arc;

/// A table a lookup can read, under the name it is read by.
#[derive(Debug, Clone, PartialEq)]
pub struct Readable {
    /// `Cycle times`, or `this.times` for one in an attribute of the object looking it up.
    pub name: String,
    pub columns: Columns,
    pub rows: Rows,
}

impl Readable {
    /// The table as a lookup reads it, if a time can be found in it.
    pub fn of(name: impl Into<String>, opened: Opened) -> Option<Readable> {
        gives_time(&opened.columns).then(|| Readable { name: name.into(), columns: opened.columns, rows: opened.rows })
    }
}

/// Whether one of its columns holds times, or tables or lists with some.
fn gives_time(columns: &Columns) -> bool {
    (0..columns.columns.len()).any(|place| columns.columns[place].kind == Type::Time || columns.inside(place).is_some_and(|inner| gives_time(&inner)))
}

/// What a lookup's fields offer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offers {
    pub tables: Arc<Vec<Readable>>,
    /// The attributes MUs have, which a column or a row can be found by.
    pub of_mus: Arc<Vec<OwnField>>,
}

/// One cell of a lookup as typed: what finds its column, empty in a list, and what finds its row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pair {
    pub column: String,
    pub row: String,
}

/// A lookup's fields.
#[derive(Debug, Clone, Default)]
pub struct LookupForm {
    pub table: String,
    /// The cell, then the cell of the table in it, and so on.
    pub cells: Vec<Pair>,
    offers: Offers,
}

/// Two are the same whose fields are, whatever they offer.
impl PartialEq for LookupForm {
    fn eq(&self, other: &LookupForm) -> bool {
        (&self.table, &self.cells) == (&other.table, &other.cells)
    }
}

impl LookupForm {
    /// Empty fields, or with the one table there is to choose.
    pub fn new(offers: Offers) -> LookupForm {
        let mut form = LookupForm { offers, ..LookupForm::default() };
        if let [only] = &form.offers.tables[..] {
            let name = only.name.clone();
            form.choose(&name);
        }
        form
    }

    /// The fields of a lookup as a model file writes it. One that can't be read stays as the
    /// table's name, for the model's problem to name.
    pub fn read(text: &str, offers: Offers) -> LookupForm {
        let Some(Ok(lookup)) = crabsim_model::Lookup::parse(text) else {
            return LookupForm { table: text.to_string(), cells: Vec::new(), offers };
        };
        let written = |entry: &crabsim_model::lookup::Entry| match entry {
            crabsim_model::lookup::Entry::Number(number) => format!("#{number}"),
            crabsim_model::lookup::Entry::Written(text) => text.clone(),
        };
        let cells = lookup.cells.iter().map(|cell| Pair { column: cell.column.as_ref().map(written).unwrap_or_default(), row: written(&cell.row) }).collect();
        LookupForm { table: lookup.table, cells, offers }
    }

    pub fn offers(&self) -> &Offers {
        &self.offers
    }

    /// Offers what the model has now, keeping what is chosen.
    pub fn offer(&mut self, fresh: Offers) {
        self.offers = fresh;
    }

    fn readable(&self) -> Option<&Readable> {
        self.offers.tables.iter().find(|table| table.name == self.table)
    }

    /// The columns of the table the pair at `level` reads. None for a table not offered.
    pub fn columns_at(&self, level: usize) -> Option<Columns> {
        let mut columns = self.readable()?.columns.clone();
        for pair in self.cells.iter().take(level) {
            columns = columns.inside(place_of(&columns, &pair.column)?)?;
        }
        Some(columns)
    }

    /// Whether the pair at `level` reads a list, whose values have no column.
    pub fn is_list(&self, level: usize) -> bool {
        match self.columns_at(level) {
            Some(columns) => columns.is_list(),
            None => self.cells.get(level).is_some_and(|pair| pair.column.is_empty() && !pair.row.is_empty()),
        }
    }

    /// The tables to choose from, with the one it reads where that isn't among them.
    pub fn tables_offered(&self) -> Entries {
        let own = (!self.table.is_empty() && self.readable().is_none()).then(|| Entry::new(self.table.clone(), "read now"));
        let of = |table: &Readable| Entry::new(table.name.clone(), count_words(table.rows.len(), table.columns.is_list()));
        Arc::new(own.into_iter().chain(self.offers.tables.iter().map(of)).collect())
    }

    /// The attributes of MUs that `fits`, each as a lookup writes it.
    fn of_mus(&self, fits: impl Fn(&Type) -> bool) -> impl Iterator<Item = Entry> {
        self.offers.of_mus.iter().filter(move |own| fits(&own.kind)).map(|own| Entry::new(format!("mu.{}", own.name), "the MU's value"))
    }

    /// What finds the column of the pair at `level`: what depends on the object and the MU first.
    pub fn columns_offered(&self, level: usize) -> Entries {
        let Some(columns) = self.columns_at(level) else { return Entries::default() };
        let headed = |is: fn(&Heading) -> bool| columns.columns.iter().any(|column| is(&column.heading));
        let mut offered = Vec::new();
        if headed(|heading| matches!(heading, Heading::Object(_))) {
            offered.push(Entry::new("this", "the column of this object"));
            offered.extend(self.of_mus(|kind| matches!(kind, Type::Object(_))));
        }
        if headed(|heading| matches!(heading, Heading::Class(_))) {
            offered.push(Entry::new("mu.class", "the column of the MU's class"));
        }
        if headed(|heading| matches!(heading, Heading::Name(_))) {
            offered.extend(self.of_mus(|kind| matches!(kind, Type::String | Type::Enum(_))));
        }
        let useful = |place: &usize| columns.columns[*place].kind == Type::Time || columns.inside(*place).is_some_and(|inner| gives_time(&inner));
        offered.extend((0..columns.columns.len()).filter(useful).map(|place| {
            let column = &columns.columns[place];
            Entry::shown(column.heading.text(), own_name(column.heading.text()), column.kind.to_string())
        }));
        Arc::new(offered)
    }

    /// What finds the row of the pair at `level`: what depends on the MU first, then the table's
    /// entries, or its places without a row index. The rows of a table in a cell differ from cell to
    /// cell, so they are found by place.
    pub fn rows_offered(&self, level: usize) -> Entries {
        /// How many places are offered of a table whose rows aren't known.
        const PLACES: usize = 20;
        let (Some(columns), Some(table)) = (self.columns_at(level), self.readable()) else { return Entries::default() };
        let mut offered = Vec::new();
        let index = columns.index().filter(|_| !columns.is_list());
        if let Some(index) = index {
            let kind = &columns.columns[index].kind;
            match kind {
                Type::Class(_) => offered.push(Entry::new("mu.class", "the row of the MU's class")),
                Type::Object(_) => offered.push(Entry::new("this", "the row of this object")),
                _ => {}
            }
            offered.extend(self.of_mus(|own| match (own, kind) {
                (Type::String | Type::Enum(_), Type::String | Type::Enum(_)) | (Type::Object(_), Type::Object(_)) => true,
                (own, kind) => own == kind,
            }));
            if level == 0 {
                let entry = |row: usize| tables::cell(&table.rows, false, Cell { row, column: index });
                offered.extend((0..table.rows.len()).filter_map(|row| {
                    let written = match entry(row)? {
                        OwnValue::Text(text) => text.clone(),
                        value => value.written(),
                    };
                    let name = own_name(&written).to_string();
                    Some(Entry::shown(written, name, format!("row {}", row + 1)))
                }));
                return Arc::new(offered);
            }
        }
        let places = if level == 0 { table.rows.len() } else { PLACES };
        offered.extend((1..=places).map(|place| Entry::new(format!("#{place}"), "by its place")));
        Arc::new(offered)
    }

    /// Reads another table, found by what fits it: this object's column where the headings are
    /// objects, and the row of the MU's class where the rows are classes'.
    pub fn choose(&mut self, table: &str) {
        self.table = table.to_string();
        self.cells = vec![Pair::default()];
        self.guess(0);
        self.follow();
    }

    /// Finds the column of the pair at `level` by `column`, and asks for the cell of a table in it.
    pub fn choose_column(&mut self, level: usize, column: &str) {
        self.cells[level].column = column.to_string();
        self.follow();
    }

    /// Fills the pair at `level` where one way to find its cell stands out.
    fn guess(&mut self, level: usize) {
        let first = |entries: Entries, stands_out: fn(&str) -> bool| match &entries[..] {
            [only] => only.value.clone(),
            [first, ..] if stands_out(&first.value) => first.value.clone(),
            _ => String::new(),
        };
        let depends = |value: &str| value == "this" || value == "mu.class";
        let (column, row) = (first(self.columns_offered(level), depends), first(self.rows_offered(level), depends));
        self.cells[level] = Pair { column: if self.is_list(level) { String::new() } else { column }, row };
    }

    /// As many pairs as there are tables one in the other on the way chosen.
    fn follow(&mut self) {
        if self.readable().is_none() {
            return;
        }
        let mut level = 0;
        while let Some(columns) = self.columns_at(level) {
            if self.cells.len() == level {
                self.cells.push(Pair::default());
                self.guess(level);
            }
            // The next is asked for once this one's column is chosen.
            let goes_on = columns.is_list() || !self.cells[level].column.is_empty();
            level += 1;
            if !goes_on {
                break;
            }
        }
        self.cells.truncate(level);
    }

    /// Whether something still has to be chosen.
    pub fn unfinished(&self) -> bool {
        self.table.is_empty() || self.cells.iter().enumerate().any(|(level, pair)| pair.row.is_empty() || (pair.column.is_empty() && !self.is_list(level)))
    }

    /// The lookup as a model file writes it, or what is still to be chosen.
    pub fn text(&self) -> Result<String, String> {
        if self.table.is_empty() {
            return Err("choose the table that gives the time".into());
        }
        if self.unfinished() {
            return Err(format!("choose the column and the row of {}", self.table));
        }
        Ok(self.written())
    }

    /// The lookup as far as it is chosen.
    pub fn written(&self) -> String {
        let pair = |pair: &Pair| if pair.column.is_empty() { format!("[{}]", pair.row) } else { format!("[{}, {}]", pair.column, pair.row) };
        format!("{}{}", self.table, self.cells.iter().map(pair).collect::<String>())
    }
}

/// The place of the column `column` finds: for one that depends on the object or the MU, the first
/// of those it can be, which are all of one type.
fn place_of(columns: &Columns, column: &str) -> Option<usize> {
    if columns.is_list() {
        return Some(0);
    }
    if let Some(number) = column.strip_prefix('#') {
        return number.trim().parse::<usize>().ok()?.checked_sub(1);
    }
    let headed = |is: fn(&Heading) -> bool| columns.columns.iter().position(|column| is(&column.heading));
    let by_heading = columns.columns.iter().position(|known| known.heading.text() == column);
    match column {
        "" => None,
        "this" => headed(|heading| matches!(heading, Heading::Object(_))),
        "mu.class" => headed(|heading| matches!(heading, Heading::Class(_))),
        // An attribute's value, which finds a column by its name or an object.
        _ => by_heading.or_else(|| if column.contains('.') { headed(|heading| !matches!(heading, Heading::Class(_))) } else { None }),
    }
}
