//! The form a table's columns are changed in (ADR 0044, spec issue 403, T12): each column's heading
//! and type, the columns of a table in its cells, and which column finds a row. Plain Rust with no
//! egui types, so it is tested without a window.

use crate::pick::{Entries, Entry};
use crate::tables::{heading_of, Names};
use crabsim_model::tables::{Columns, Heading, TableColumn, NO_INDEX};
use crabsim_model::types::{COLLECTION_TYPES, OWN_ATTRIBUTE_TYPES};
use crabsim_model::{own_name, Model, Type, BUILT_IN_MU_CLASS};
use std::sync::Arc;

/// One column in the form.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnRow {
    pub heading: String,
    /// The heading it had, which stays an object's or a class's while its text does.
    was: Option<Heading>,
    /// Its type, as a model file writes it.
    pub kind: String,
    /// Where it stood before, whose cells it keeps.
    pub from: Option<usize>,
    /// The columns of the tables in its cells, while it is of type Table.
    pub inner: ColumnsForm,
}

/// A table's columns being changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColumnsForm {
    pub rows: Vec<ColumnRow>,
    /// The column whose entries find a row, or none: rows are found by their number only.
    pub index: Option<usize>,
}

impl ColumnsForm {
    pub fn of(columns: &Columns) -> ColumnsForm {
        let row = |(place, column): (usize, &TableColumn)| ColumnRow {
            heading: column.heading.text().to_string(),
            was: Some(column.heading.clone()),
            kind: column.kind.to_string(),
            from: Some(place),
            inner: column.inner.as_deref().map(ColumnsForm::of).unwrap_or_default(),
        };
        let index = if columns.columns.is_empty() { Some(0) } else { columns.index() };
        ColumnsForm { rows: columns.columns.iter().enumerate().map(row).collect(), index }
    }

    /// A new column last, of the type of the one before it.
    pub fn add(&mut self) {
        let kind = self.rows.last().map_or("String", |row| &row.kind).to_string();
        self.rows.push(ColumnRow { heading: String::new(), was: None, kind, from: None, inner: ColumnsForm::default() });
        if self.rows.len() == 1 {
            self.index = Some(0);
        }
    }

    /// A new column last with this heading and type, as one giving an order's MUs an attribute.
    pub fn add_called(&mut self, heading: &str, kind: &Type) {
        self.add();
        if let Some(row) = self.rows.last_mut() {
            (row.heading, row.kind) = (heading.to_string(), kind.to_string());
        }
    }

    pub fn remove(&mut self, place: usize) {
        if place >= self.rows.len() {
            return;
        }
        self.rows.remove(place);
        self.index = match self.index {
            Some(index) if index > place => Some(index - 1),
            Some(index) if index == place => None,
            index => index,
        };
    }

    /// Moves a column one place up or down, the row index with it.
    pub fn shift(&mut self, place: usize, down: bool) {
        let to = if down { place + 1 } else { place.wrapping_sub(1) };
        if place >= self.rows.len() || to >= self.rows.len() {
            return;
        }
        self.rows.swap(place, to);
        self.index = self.index.map(|index| if index == place { to } else if index == to { place } else { index });
    }

    /// The columns as they stand in the form, or what is missing.
    pub fn columns(&self, names: &Names) -> Result<Columns, String> {
        let model = names.model();
        let mut columns: Vec<TableColumn> = Vec::with_capacity(self.rows.len());
        for (place, row) in self.rows.iter().enumerate() {
            // A list's values stand under no heading.
            if row.heading.trim().is_empty() && row.was != Some(Heading::Name(String::new())) {
                return Err(format!("Column {} has no heading: a column is found by it", place + 1));
            }
            let heading = heading_of(&row.heading, row.was.as_ref(), names);
            if columns.iter().any(|column| column.heading.text() == heading.text()) {
                return Err(format!("Two columns are headed `{}`: a column is found by its heading", heading.text()));
            }
            let kind = read_type(model, &row.kind).ok_or_else(|| format!("`{}` is no type", row.kind))?;
            let inner = (kind == Type::Table).then(|| row.inner.columns(names).map(Arc::new)).transpose().map_err(|why| format!("In {}: {why}", heading.text()))?;
            columns.push(TableColumn { heading, kind, inner });
        }
        let row_index = match self.index {
            _ if columns.is_empty() => None,
            Some(0) => None,
            Some(index) => columns.get(index).map(|column| column.heading.text().to_string()),
            None => Some(NO_INDEX.to_string()),
        };
        Ok(Columns { columns: columns.into(), row_index })
    }

    /// Where each column stood before.
    pub fn from(&self) -> Vec<Option<usize>> {
        self.rows.iter().map(|row| row.from).collect()
    }
}

/// A type by its name, an enum of the model's among them.
pub fn read_type(model: &Model, text: &str) -> Option<Type> {
    let kind = Type::read(text, &|name| model.enum_named(name).map(|found| found.name.clone()))?;
    Some(kind)
}

/// The types a column can have, or a list's values without `collections`: each with what it is.
pub fn types_offered(model: &Model, collections: bool) -> Entries {
    let plain = OWN_ATTRIBUTE_TYPES.into_iter().map(|name| Entry::new(name, crate::entry_rows::type_says(name)));
    let class = [Entry::new(Type::Class(Some(BUILT_IN_MU_CLASS.into())).to_string(), "an MU class"), Entry::new("Class", "a class")];
    let nested = COLLECTION_TYPES.into_iter().map(|name| if name == "Table" { Entry::new("Table", "a table in each cell") } else { Entry::new("List<Object>", "a list of objects in each cell") });
    let lists = ["String", "Int", "Float", "Time"].into_iter().map(|of| Entry::new(format!("List<{of}>"), "a list in each cell"));
    let enums = model.enums.iter().map(|own| Entry::new(own.name.clone(), own.words.join(", ")));
    let of_class = model.classes.iter().filter(|class| !class.refines_built_in() && !model.is_mu_class(&class.name) && !model.is_table_class(&class.name)).map(|class| Entry::new(Type::Object(Some(class.name.clone())).to_string(), format!("an object of class {}", own_name(&class.name))));
    Arc::new(plain.chain(class).chain(nested.chain(lists).filter(|_| collections)).chain(enums).chain(of_class).collect())
}
