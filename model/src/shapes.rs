//! Renaming objects, classes and enums in tables (ADR 0044): in the headings, types and cells of their
//! columns, in a model held in memory and in a file's JSON, whatever its problems. A cell or a
//! lookup's entry names an object only where its column says so, so a rename first works out the
//! columns of every table there is, [`Shapes`].

use crate::tables::{Columns, Heading, TableColumn};
use crate::types::in_type;
use crate::using::LinkedLibrary;
use crate::{Attributes, Model, OwnValue, Type, PATH_SEPARATOR};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// The columns of a model's tables, by what a line and the file call them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shapes {
    /// Of each table, by its name.
    pub(crate) tables: HashMap<String, Columns>,
    /// Of each attribute of the user's own, by its name: several classes may declare one.
    pub(crate) own: HashMap<String, Vec<Columns>>,
    /// What each class gives its tables and its attributes, by its name.
    pub(crate) classes: HashMap<String, ClassShapes>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ClassShapes {
    /// Its columns, for a class of tables.
    pub columns: Option<Columns>,
    /// Those of each attribute of the user's own that is a table or list.
    pub own: HashMap<String, Columns>,
}

/// What a rename is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What<'a> {
    Object,
    Class,
    /// A word of this enum.
    Word(&'a str),
}

impl What<'_> {
    pub(crate) fn heads(self, heading: &Heading) -> bool {
        matches!((self, heading), (What::Object, Heading::Object(_)) | (What::Class, Heading::Class(_)))
    }

    /// Whether a value of this type names one.
    pub(crate) fn is_in(self, kind: &Type) -> bool {
        match (self, kind) {
            (What::Object, Type::Object(_)) | (What::Class, Type::Class(_)) => true,
            (What::Word(of), Type::Enum(name)) => of == name,
            _ => false,
        }
    }
}

/// What a file doesn't say of the classes its libraries give it and of the code it calls, which a
/// rename in it needs.
#[derive(Debug, Clone, Default)]
pub struct LibraryNames {
    /// The attributes holding objects that they declare, by name.
    pub objects: Vec<String>,
    /// The columns of their tables.
    pub tables: Shapes,
    /// Where the modules are whose functions the file calls, which say what each parameter holds.
    /// Without it, the values given to parameters can't be told apart.
    pub code: Option<crate::CodeFiles>,
}

impl Model {
    /// What renaming in the model's file has to know of its libraries' classes
    /// ([`crate::rename_in_file_with`]), `code` being left to the caller, who knows where the file is
    /// ([`Model::code_files`]).
    pub fn library_names(&self) -> LibraryNames {
        let declared = self.classes.iter().filter(|class| class.library.is_some()).flat_map(|class| class.attributes.own_attributes.iter().flatten());
        let objects = declared.filter(|own| matches!(own.kind, Type::Object(_))).map(|own| own.name.clone()).collect();
        LibraryNames { objects, tables: Shapes::of(self, true, &Shapes::default()), code: None }
    }

    /// The same for the `library.json` of a draft of the model's, which names the classes of the
    /// libraries it builds on as `draft` does.
    pub fn library_names_in(&self, draft: &crate::Library) -> LibraryNames {
        let on = self.built_on_by(draft).into_iter().map(|(name, linked)| (vec![name], linked));
        LibraryNames { objects: self.library_names().objects, tables: Shapes::beyond(on, &self.linked, 0), code: None }
    }
}

impl LibraryNames {
    /// Follows a class of a library that is renamed, so that the next rename finds it by its new name.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        if let Some(its) = self.tables.classes.remove(from) {
            self.tables.classes.insert(to.to_string(), its);
        }
        // Which column holds a class or is headed by one doesn't depend on the class it names, so the
        // names in the columns may stay.
    }
}

impl ClassShapes {
    /// Those of a built-in class.
    fn built_in(name: &str) -> ClassShapes {
        let columns = match name {
            "Table" => Some(Columns::default()),
            "List" => Some(Columns::of_list(&Type::Float)),
            crate::ORDER_LIST => Some(crate::orders::COLUMNS.clone()),
            _ => None,
        };
        ClassShapes { columns, own: HashMap::new() }
    }

    fn is_empty(&self) -> bool {
        self.columns.is_none() && self.own.is_empty()
    }
}

impl Shapes {
    /// The columns of the model's tables, or with `of_libraries` those of its libraries' classes alone.
    /// `beyond` has those of classes its own derive from that aren't in it.
    pub(crate) fn of(model: &Model, of_libraries: bool, beyond: &Shapes) -> Shapes {
        let mut shapes = beyond.clone();
        for class in model.classes.iter().filter(|class| !of_libraries || class.library.is_some()) {
            shapes.add(class.name.clone(), of_model_class(model, &class.name, beyond, 0));
        }
        if !of_libraries {
            for (index, instance) in model.instances.iter().enumerate().filter(|(_, instance)| model.is_table_class(&instance.class)) {
                let Some(resolved) = model.resolve(index) else { continue };
                shapes.tables.insert(instance.name.clone(), resolved.attributes.table_columns(resolved.built_in));
            }
        }
        shapes
    }

    /// Those of what the class or, with `instance`, the instance called `name` gives, an instance of
    /// `class`.
    pub(crate) fn given(&self, name: &str, class: &str, instance: bool) -> ClassShapes {
        let of_class = self.classes.get(class);
        if !instance {
            return of_class.cloned().unwrap_or_default();
        }
        ClassShapes { columns: self.tables.get(name).cloned(), own: of_class.map(|class| class.own.clone()).unwrap_or_default() }
    }

    fn add(&mut self, class: String, its: ClassShapes) {
        if its.is_empty() {
            return;
        }
        for (name, columns) in &its.own {
            let known = self.own.entry(name.clone()).or_default();
            if !known.contains(columns) {
                known.push(columns.clone());
            }
        }
        self.classes.insert(class, its);
    }

    /// Those of the classes of `libraries`, each under the names a class deriving from it may give it
    /// in front, with those of the libraries they build on among `linked` in turn.
    pub(crate) fn beyond<'a>(libraries: impl Iterator<Item = (Vec<&'a str>, &'a LinkedLibrary)>, linked: &[LinkedLibrary], depth: usize) -> Shapes {
        let mut shapes = Shapes::default();
        if depth > linked.len() {
            return shapes;
        }
        for (names, on) in libraries {
            let its = Shapes::of(&on.library.as_model(), false, &Shapes::beyond(on.building_on(linked), linked, depth + 1));
            for class in &on.library.classes {
                let Some(found) = its.classes.get(&class.name) else { continue };
                for name in &names {
                    shapes.add(format!("{name}{PATH_SEPARATOR}{}", class.name), found.clone());
                }
            }
        }
        shapes
    }

    /// The columns of the tables of a file's JSON, as far as it can be read, whose libraries' classes
    /// have those of `libraries`.
    pub(crate) fn of_file(file: &Value, libraries: &Shapes) -> Shapes {
        let list = |key: &str| file.get(key).and_then(Value::as_array).into_iter().flatten();
        let classes: HashMap<&str, &Value> = list("classes").filter_map(|class| Some((class.get("name")?.as_str()?, class))).collect();
        let mut shapes = libraries.clone();
        for name in classes.keys() {
            let its = of_class(name, &classes, libraries, 0);
            shapes.add(name.to_string(), its);
        }
        for instance in list("instances") {
            let (Some(name), Some(class)) = (instance.get("name").and_then(Value::as_str), instance.get("class").and_then(Value::as_str)) else { continue };
            let columns = shapes.classes.get(class).map_or_else(|| ClassShapes::built_in(class).columns, |class| class.columns.clone());
            if let Some(columns) = columns {
                shapes.tables.insert(name.to_string(), with_own(columns, instance.get("attributes")));
            }
        }
        shapes
    }
}

/// The columns of what a class of the model gives, followed up to a built-in class or one of `beyond`.
fn of_model_class(model: &Model, name: &str, beyond: &Shapes, depth: usize) -> ClassShapes {
    let Some(class) = model.class(name).filter(|_| depth <= model.classes.len()) else {
        return beyond.classes.get(name).cloned().unwrap_or_else(|| ClassShapes::built_in(name));
    };
    let mut its = match class.parent.as_str() {
        // A built-in class's own values for this model.
        parent if parent == name || parent.is_empty() => ClassShapes::built_in(name),
        parent => of_model_class(model, parent, beyond, depth + 1),
    };
    let attributes = &class.attributes;
    if let Some(kind) = attributes.value_type.as_ref().filter(|_| its.columns.as_ref().is_some_and(Columns::is_list)) {
        its.columns = Some(Columns::of_list(kind));
    } else if let Some(columns) = its.columns.as_mut().filter(|columns| !columns.is_list()) {
        if let Some(own) = &attributes.columns {
            columns.columns = own.clone();
        }
        if attributes.row_index.is_some() {
            columns.row_index = attributes.row_index.clone();
        }
    }
    for own in attributes.own_attributes.iter().flatten() {
        if let Some(columns) = crate::tables::columns_of(&own.kind, own.table.as_ref().map(|table| &table.columns)) {
            its.own.insert(own.name.clone(), columns);
        }
    }
    its
}

fn of_class(name: &str, classes: &HashMap<&str, &Value>, libraries: &Shapes, depth: usize) -> ClassShapes {
    let Some(class) = classes.get(name).filter(|_| depth <= classes.len()) else {
        return libraries.classes.get(name).cloned().unwrap_or_else(|| ClassShapes::built_in(name));
    };
    let mut its = match class.get("parent").and_then(Value::as_str) {
        Some(parent) => of_class(parent, classes, libraries, depth + 1),
        None => ClassShapes::built_in(name),
    };
    let attributes = class.get("attributes");
    its.columns = its.columns.map(|columns| with_own(columns, attributes));
    for (name, declared) in attributes.and_then(|attributes| attributes.get("own_attributes")).and_then(Value::as_object).into_iter().flatten() {
        let table = Columns { columns: json_columns(declared.get("columns")).unwrap_or_default(), row_index: text_of(declared, "row_index") };
        match crate::tables::columns_of(&json_type(declared.get("type")), Some(&table)) {
            Some(columns) => its.own.insert(name.clone(), columns),
            None => its.own.remove(name),
        };
    }
    its
}

/// The columns a class gives with what the attributes of what is made from it change.
fn with_own(mut columns: Columns, attributes: Option<&Value>) -> Columns {
    let Some(attributes) = attributes else { return columns };
    if columns.is_list() {
        return attributes.get("value_type").map_or(columns, |kind| Columns::of_list(&json_type(Some(kind))));
    }
    if let Some(own) = json_columns(attributes.get("columns")) {
        columns.columns = own;
    }
    if let Some(index) = text_of(attributes, "row_index") {
        columns.row_index = Some(index);
    }
    columns
}

fn text_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A type as a file writes it, whatever enums there are: text when it is none.
fn json_type(value: Option<&Value>) -> Type {
    value.and_then(Value::as_str).and_then(|kind| Type::read(kind, &|name| Some(name.to_string()))).unwrap_or(Type::String)
}

fn json_columns(value: Option<&Value>) -> Option<Arc<[TableColumn]>> {
    let column = |value: &Value| {
        let heading = [("name", Heading::Name as fn(String) -> Heading), ("object", Heading::Object), ("class", Heading::Class)].into_iter().find_map(|(key, heading)| Some(heading(text_of(value, key)?)));
        let kind = json_type(value.get("type"));
        let inner = (kind == Type::Table).then(|| Arc::new(Columns { columns: json_columns(value.get("columns")).unwrap_or_default(), row_index: text_of(value, "row_index") }));
        TableColumn { heading: heading.unwrap_or(Heading::Name(String::new())), kind, inner }
    };
    Some(value?.as_array()?.iter().map(column).collect())
}

// ---------- In a file ----------

/// A rename of one kind of thing in a file: the new name of one of these.
pub(crate) type NewName<'a> = &'a dyn Fn(&str) -> Option<String>;

fn rename_value(value: &mut Value, new: NewName<'_>) {
    if let Some(name) = value.as_str().and_then(new) {
        *value = name.into();
    }
}

/// Renames a class, or with `an_enum` an enum, in a type as a file writes it.
pub(crate) fn rename_type_in_json(value: Option<&mut Value>, new: NewName<'_>, an_enum: bool) {
    let Some(value) = value else { return };
    let Some(mut kind) = value.as_str().and_then(|kind| Type::read(kind, &|name| Some(name.to_string()))) else { return };
    let mut changed = false;
    in_type(&mut kind, &mut |kind| {
        let name = match kind {
            Type::Object(Some(name)) | Type::Class(Some(name)) if !an_enum => name,
            Type::Enum(name) if an_enum => name,
            _ => return,
        };
        if let Some(to) = new(name) {
            *name = to;
            changed = true;
        }
    });
    if changed {
        *value = kind.to_string().into();
    }
}

/// Renames in the headings and types of the columns that `owner`, a table's attributes, an attribute's
/// declaration or a column of tables, has, and in its `row_index`.
pub(crate) fn rename_columns_in_json(owner: &mut Value, what: What<'_>, new: NewName<'_>) {
    let key = match what {
        What::Object => Some("object"),
        What::Class => Some("class"),
        What::Word(_) => None,
    };
    let mut headed = Vec::new();
    for column in owner.get_mut("columns").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(heading) = key.and_then(|key| column.get_mut(key)) {
            headed.extend(heading.as_str().map(str::to_string));
            rename_value(heading, new);
        }
        if what == What::Class {
            rename_type_in_json(column.get_mut("type"), new, false);
        }
        rename_columns_in_json(column, what, new);
    }
    if let Some(index) = owner.get_mut("row_index").filter(|index| index.as_str().is_some_and(|index| headed.iter().any(|heading| heading == index))) {
        rename_value(index, new);
    }
}

/// Renames in the enums that types in `owner`'s columns name.
pub(crate) fn rename_enum_in_columns(owner: &mut Value, new: NewName<'_>) {
    for column in owner.get_mut("columns").and_then(Value::as_array_mut).into_iter().flatten() {
        rename_type_in_json(column.get_mut("type"), new, true);
        rename_enum_in_columns(column, new);
    }
}

/// Renames in rows of these columns, or a list's values, as a file writes them.
pub(crate) fn rename_rows_in_json(rows: Option<&mut Value>, columns: &Columns, what: What<'_>, new: NewName<'_>) {
    let places = places(columns, what);
    if places.is_empty() {
        return;
    }
    for row in rows.and_then(Value::as_array_mut).into_iter().flatten() {
        for &at in &places {
            let cell = if columns.is_list() { Some(&mut *row) } else { row.get_mut(at) };
            match (cell, columns.inside(at)) {
                (Some(cell), Some(inner)) => rename_rows_in_json(Some(cell), &inner, what, new),
                (Some(cell), None) => rename_value(cell, new),
                (None, _) => {}
            }
        }
    }
}

/// The places of the columns whose cells may name one, tables in cells included.
fn places(columns: &Columns, what: What<'_>) -> Vec<usize> {
    let may = |at: usize| match columns.inside(at) {
        Some(inner) => !places(&inner, what).is_empty(),
        None => what.is_in(&columns.columns[at].kind),
    };
    (0..columns.columns.len()).filter(|&at| may(at)).collect()
}

// ---------- In memory ----------

/// Renames in rows held in memory, taking a copy of what others share only where something is renamed.
fn rename_rows(rows: &mut Arc<[Option<OwnValue>]>, columns: &Columns, what: What<'_>, from: &str, to: &str) {
    let places = places(columns, what);
    if places.is_empty() || !rows.iter().any(|row| names(row, columns, &places, what, from)) {
        return;
    }
    let list = columns.is_list();
    for row in Arc::make_mut(rows).iter_mut() {
        if !names(row, columns, &places, what, from) {
            continue;
        }
        let rename = |cell: &mut Option<OwnValue>, at: usize| match (cell, columns.inside(at)) {
            (Some(OwnValue::List(rows)), Some(inner)) => rename_rows(rows, &inner, what, from, to),
            (Some(OwnValue::Text(name)), None) if name == from => *name = to.to_string(),
            _ => {}
        };
        match row {
            row if list => rename(row, 0),
            Some(OwnValue::List(cells)) => {
                let cells = Arc::make_mut(cells);
                places.iter().for_each(|&at| if let Some(cell) = cells.get_mut(at) { rename(cell, at) });
            }
            _ => {}
        }
    }
}

/// Whether a row of these columns names it in one of its cells at `at`.
fn names(row: &Option<OwnValue>, columns: &Columns, at: &[usize], what: What<'_>, name: &str) -> bool {
    let cell = |cell: Option<&OwnValue>, at: usize| match (cell, columns.inside(at)) {
        (Some(OwnValue::List(rows)), Some(inner)) => {
            let at = places(&inner, what);
            rows.iter().any(|row| names(row, &inner, &at, what, name))
        }
        (Some(OwnValue::Text(text)), None) => text == name,
        _ => false,
    };
    match row {
        row if columns.is_list() => cell(row.as_ref(), 0),
        Some(OwnValue::List(cells)) => at.iter().any(|&at| cell(cells.get(at).and_then(Option::as_ref), at)),
        _ => false,
    }
}

/// Changes columns held in memory, those of tables in their cells included.
fn each_column(columns: &mut Arc<[TableColumn]>, change: &mut dyn FnMut(&mut TableColumn)) {
    for column in Arc::make_mut(columns) {
        change(column);
        if let Some(inner) = &mut column.inner {
            each_column(&mut Arc::make_mut(inner).columns, change);
        }
    }
}

impl Attributes {
    /// Gives `change` every type these attributes name, a list's by that of its values: attributes of
    /// the user's own, a table's columns and a list's values.
    pub(crate) fn each_type(&mut self, change: &mut dyn FnMut(&mut Type)) {
        for attribute in self.own_attributes.iter_mut().flatten() {
            change(&mut attribute.kind);
            if let Some(table) = &mut attribute.table {
                each_column(&mut Arc::make_mut(table).columns.columns, &mut |column| change(&mut column.kind));
            }
        }
        if let Some(columns) = &mut self.columns {
            each_column(columns, &mut |column| change(&mut column.kind));
        }
        if let Some(kind) = &mut self.value_type {
            change(kind);
        }
    }

    /// Renames the class `from` to `to` in the columns and cells of the tables these attributes give,
    /// `its` the columns they have: a table's own, and those of its attributes by name.
    pub(crate) fn rename_class_in_tables(&mut self, from: &str, to: &str, its: &ClassShapes) {
        let what = What::Class;
        if let (Some(rows), Some(columns)) = (&mut self.rows, &its.columns) {
            rename_rows(rows, columns, what, from, to);
        }
        for (name, value) in &mut self.own_values {
            if let (OwnValue::List(rows), Some(columns)) = (value, its.own.get(name)) {
                rename_rows(rows, columns, what, from, to);
            }
        }
        for attribute in self.own_attributes.iter_mut().flatten() {
            if let (Some(OwnValue::List(rows)), Some(columns)) = (&mut attribute.default, its.own.get(&attribute.name)) {
                rename_rows(rows, columns, what, from, to);
            }
        }
        // Then the columns, and the row index naming one.
        let index = |columns: &Arc<[TableColumn]>, index: &mut Option<String>| {
            if index.as_deref() == Some(from) && columns.iter().any(|column| column.heading == Heading::Class(from.to_string())) {
                *index = Some(to.to_string());
            }
        };
        let heading = &mut |column: &mut TableColumn| {
            if column.heading == Heading::Class(from.to_string()) {
                column.heading = Heading::Class(to.to_string());
            }
            if let Some(inner) = &mut column.inner {
                let inner = Arc::make_mut(inner);
                index(&inner.columns.clone(), &mut inner.row_index);
            }
        };
        for table in self.own_attributes.iter_mut().flatten().filter_map(|attribute| attribute.table.as_mut()) {
            let columns = &mut Arc::make_mut(table).columns;
            index(&columns.columns, &mut columns.row_index);
            each_column(&mut columns.columns, heading);
        }
        if let Some(columns) = &its.columns {
            index(&columns.columns, &mut self.row_index);
        }
        if let Some(columns) = &mut self.columns {
            each_column(columns, heading);
        }
        self.each_type(&mut |kind| {
            in_type(kind, &mut |kind| {
                if let Type::Object(Some(class)) | Type::Class(Some(class)) = kind
                    && class == from
                {
                    *class = to.to_string();
                }
            })
        });
    }
}
