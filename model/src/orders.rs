//! Order lists in a model file (ADR 0044, spec issue 403): the built-in class `Order list`, a `Table`
//! with the columns `Product`, `Count` and `Start`, which a Source's `orders` names, and what a
//! Source makes.
//!
//! ```json
//! { "name": "Orders", "class": "Order list", "attributes": {
//!     "rows": [["Frame", 20, null], ["Door", 5, "08:00:00"]] } },
//! { "name": "In", "class": "Source", "attributes": { "interval": "00:01:00", "orders": "Orders" } }
//! ```
//!
//! Its columns are found by their headings. One headed like an attribute of the MUs' classes gives each
//! MU of an order that value. How a run works a list off is in the engine's `orders.rs`.

use crate::tables::{Columns, Heading, TableColumn, NO_INDEX};
use crate::types::with_article;
use crate::{Attribute, Attributes, AttributeTable, Class, Model, Origin, OwnValue, Resolved, Type, WorkStep, BUILT_IN_MU_CLASS, ORDER_LIST};
use std::collections::HashMap;
use std::sync::LazyLock;

/// The column with the MU class an order is of.
pub const PRODUCT: &str = "Product";
/// The column with how many MUs it is for.
pub const COUNT: &str = "Count";
/// The column with the time from which it may begin, which may be empty or left out.
pub const START: &str = "Start";

/// An MU class's built-in attributes, which an order's MUs have from their class.
const OF_THE_CLASS: [&str; 5] = ["length", "width", "booking_point", "work_plan", "capacity"];

/// The columns of an order list that gives none of its own, whose rows are found by number: two
/// orders may be of one product.
pub(crate) static COLUMNS: LazyLock<Columns> = LazyLock::new(|| {
    let column = |name: &str, kind: Type| TableColumn { heading: Heading::Name(name.into()), kind, inner: None };
    let columns = [column(PRODUCT, Type::Class(Some(BUILT_IN_MU_CLASS.into()))), column(COUNT, Type::Int), column(START, Type::Time)];
    Columns { columns: columns.into(), row_index: Some(NO_INDEX.into()) }
});

/// The class `Order list` as if a model had it, in the chain of every class of order lists.
pub(crate) static CLASS: LazyLock<Class> = LazyLock::new(|| {
    let attributes = Attributes { columns: Some(COLUMNS.columns.clone()), row_index: COLUMNS.row_index.clone(), ..Attributes::default() };
    Class { attributes, ..Class::new(ORDER_LIST, "Table") }
});

/// Which columns of an order list say what, by their places.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderColumns {
    pub product: usize,
    /// The MU class the products are of.
    pub product_class: String,
    pub count: usize,
    pub start: Option<usize>,
    /// The columns giving each MU a value of the attribute they are headed by.
    pub values: Vec<usize>,
}

/// What a Source makes of one MU class.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    /// The MU class.
    pub class: String,
    pub kind: crabsim::MuKind,
    /// The work plan its MUs follow, empty for none.
    pub plan: Vec<WorkStep>,
    /// How many of the Source's MUs are of it, from 0 to 1: with an order list, by its orders' counts.
    pub share: f64,
}

/// A row's cell, none where it is empty or the row isn't one.
fn cell(row: &Option<OwnValue>, column: usize) -> Option<&OwnValue> {
    match row {
        Some(OwnValue::List(cells)) => cells.get(column)?.as_ref(),
        _ => None,
    }
}

/// Of a Source's attributes, `orders` takes the place of `mu_class` and `limit`, and `mu_class` that of
/// `orders`: whichever is given nearer counts, `distance` telling how near each is. What doesn't count
/// is taken out.
pub(crate) fn settle(attributes: &mut Attributes, origins: &mut [(Attribute, Origin)], distance: impl Fn(Attribute, &[(Attribute, Origin)]) -> usize) {
    if attributes.orders.is_none() {
        return;
    }
    let by_class = attributes.mu_class.is_some() && distance(Attribute::MuClass, origins) < distance(Attribute::Orders, origins);
    let out: &[Attribute] = if by_class { &[Attribute::Orders, Attribute::RepeatOrders] } else { &[Attribute::MuClass, Attribute::Limit] };
    for &attribute in out {
        attributes.take(attribute, &Attributes::default());
        origins.iter_mut().filter(|(of, _)| *of == attribute).for_each(|(_, origin)| *origin = Origin::BuiltIn);
    }
}

impl Model {
    /// Whether `class` is the built-in `Order list` or a class derived from it, whose chain is sound.
    pub fn is_order_list(&self, class: &str) -> bool {
        class == ORDER_LIST || self.chain(class).is_some_and(|(chain, _)| chain.iter().any(|link| link.name == ORDER_LIST))
    }

    /// The order list the Source at `index` works off, as its place among the instances. `None` if it
    /// isn't a Source or has none.
    pub fn orders_of(&self, index: usize) -> Option<usize> {
        let resolved = self.resolve(index).filter(|resolved| resolved.built_in == "Source")?;
        self.order_list(resolved.attributes.orders.as_deref()?)
    }

    fn order_list(&self, name: &str) -> Option<usize> {
        self.instances.iter().position(|instance| instance.name == name).filter(|&index| self.is_order_list(&self.instances[index].class))
    }

    /// Which of an order list's columns say what, or everything wrong with them, each with the pointer
    /// below the table's attributes. `mus` are the model's attributes (`attribute_table`).
    pub(crate) fn order_columns(&self, columns: &Columns, mus: &AttributeTable) -> Result<OrderColumns, Vec<(String, String)>> {
        let mut problems = Vec::new();
        let named = |column: &TableColumn| match &column.heading {
            Heading::Name(name) => Some(name.clone()),
            _ => None,
        };
        let place = |name: &str| columns.columns.iter().position(|column| named(column).as_deref() == Some(name));
        let mut found = |name: &str, kind: &str, says: &str, fits: &dyn Fn(&Type) -> bool| {
            let Some(at) = place(name) else {
                if name != START {
                    let others = columns.columns.iter().filter_map(named).filter(|other| ![PRODUCT, COUNT, START].contains(&other.as_str())).collect::<Vec<_>>();
                    let guess = crate::suggest::closest(name, others.iter().map(String::as_str)).map_or(String::new(), |other| format!(" (is it `{other}`?)"));
                    problems.push(("/columns".into(), format!("an order list needs a column named `{name}` of type {kind}, {says}{guess}")));
                }
                return None;
            };
            let has = &columns.columns[at].kind;
            if !fits(has) {
                problems.push((format!("/columns/{at}/type"), format!("an order list's `{name}` is of type {kind}, {says}, and this one is {}", with_article(has))));
                return None;
            }
            Some(at)
        };
        let product = found(PRODUCT, "Class<MU>", "the MU class of each order's MUs", &|kind| matches!(kind, Type::Class(Some(class)) if self.is_mu_class(class)));
        let count = found(COUNT, "Int", "how many MUs each order is for", &|kind| *kind == Type::Int);
        let start = found(START, "Time", "from when each order may begin", &|kind| *kind == Type::Time);
        let mut values = Vec::new();
        for (at, column) in columns.columns.iter().enumerate() {
            let Some(name) = named(column).filter(|name| ![PRODUCT, COUNT, START].contains(&name.as_str()) && self.mus_have(name)) else { continue };
            match mus.kind(&name) {
                Some(kind) if *kind != column.kind => problems.push((
                    format!("/columns/{at}/type"),
                    format!("an order list's column `{name}` gives each MU its attribute `{name}`, which is {}, so the column is too, and not {}: or name it otherwise", with_article(kind), with_article(&column.kind)),
                )),
                _ => values.push(at),
            }
        }
        match (product, count) {
            (Some(product), Some(count)) if problems.is_empty() => {
                let Type::Class(Some(product_class)) = columns.columns[product].kind.clone() else { unreachable!("it fits") };
                Ok(OrderColumns { product, product_class, count, start, values })
            }
            _ => Err(problems),
        }
    }

    /// What is wrong with an order list's orders beyond their types: one without its product or count,
    /// which a Source would wait at, or of fewer than none. Each with the pointer below the rows and its
    /// row, `most` of them.
    pub(crate) fn order_problems(&self, rows: &[Option<OwnValue>], columns: &OrderColumns, most: usize) -> Vec<(String, Option<usize>, String)> {
        let mut problems = Vec::new();
        for (place, row) in rows.iter().enumerate().filter(|(_, row)| matches!(row, Some(OwnValue::List(_)))) {
            for (at, name, example) in [(columns.product, PRODUCT, "the MU class to make"), (columns.count, COUNT, "how many to make")] {
                if cell(row, at).is_none() {
                    problems.push((format!("/{place}/{at}"), Some(place), format!("this order has no `{name}`, {example}, so a Source would wait at it for good")));
                }
            }
            if let Some(OwnValue::Number(count)) = cell(row, columns.count).filter(|count| matches!(count, OwnValue::Number(count) if *count < 0.0)) {
                problems.push((format!("/{place}/{}", columns.count), Some(place), format!("an order is for 0 MUs or more, not {}", crate::expect::plain(*count))));
            }
            if problems.len() >= most {
                break;
            }
        }
        problems.truncate(most);
        problems
    }

    /// The columns and rows of the order list called `name`. `None` if there is no such list or its
    /// columns aren't an order list's.
    fn read_orders(&self, name: &str) -> Option<(OrderColumns, Resolved)> {
        let list = self.resolve(self.order_list(name)?)?;
        let columns = self.order_columns(&list.attributes.table_columns(list.built_in), &AttributeTable::default()).ok()?;
        Some((columns, list))
    }

    /// The products the orders written in the list called `name` are of, each once with how many MUs
    /// they are for, in the order first named.
    fn ordered(&self, name: &str) -> Vec<(String, f64)> {
        let Some((columns, list)) = self.read_orders(name) else { return Vec::new() };
        let mut ordered: Vec<(&str, f64)> = Vec::new();
        let mut places: HashMap<&str, usize> = HashMap::new();
        for row in list.attributes.rows.iter().flat_map(|rows| rows.iter()) {
            let (Some(OwnValue::Text(product)), Some(OwnValue::Number(count))) = (cell(row, columns.product), cell(row, columns.count)) else { continue };
            if *count < 1.0 {
                continue;
            }
            let at = *places.entry(product).or_insert_with(|| {
                ordered.push((product, 0.0));
                ordered.len() - 1
            });
            ordered[at].1 += count;
        }
        ordered.into_iter().map(|(product, count)| (product.to_string(), count)).collect()
    }

    /// What the Source at `index` makes: MUs of its MU class with its own values, or of each class its
    /// order list has an order for, as that class says. Empty for a list without orders, which code may
    /// add, and if it isn't a Source or its MU class isn't one.
    pub fn makes(&self, index: usize) -> Vec<Made> {
        let Some(resolved) = self.resolve(index).filter(|resolved| resolved.built_in == "Source") else { return Vec::new() };
        let made = |class: &str, own: Option<crate::MuValues>, share: f64| {
            let mut values = self.resolve_class(class).filter(|resolved| resolved.built_in == BUILT_IN_MU_CLASS)?.attributes;
            if let Some(own) = own {
                values.length = own.length.or(values.length);
                values.width = own.width.or(values.width);
                values.booking_point = own.booking_point.or(values.booking_point);
                values.work_plan = own.work_plan.or(values.work_plan);
            }
            Some(Made { class: class.to_string(), kind: crate::mu_kind(&values), plan: values.work_plan.unwrap_or_default(), share })
        };
        let attributes = resolved.attributes;
        let Some(orders) = &attributes.orders else {
            return attributes.mu_class.and_then(|class| made(&class, attributes.mu_values, 1.0)).into_iter().collect();
        };
        let ordered = self.ordered(orders);
        let all: f64 = ordered.iter().map(|(_, count)| count).sum();
        ordered.iter().filter_map(|(class, count)| made(class, None, count / all)).collect()
    }

    /// The instances and classes, in file order, whose own rows hold an order of one of `classes`.
    pub fn ordering(&self, classes: &[String]) -> Vec<String> {
        let orders = |resolved: Option<Resolved>, class: &str, own: &Option<_>| {
            let Some(resolved) = resolved.filter(|_| own.is_some() && self.is_order_list(class)) else { return false };
            let Ok(columns) = self.order_columns(&resolved.attributes.table_columns(resolved.built_in), &AttributeTable::default()) else { return false };
            resolved.attributes.rows.iter().flat_map(|rows| rows.iter()).any(|row| matches!(cell(row, columns.product), Some(OwnValue::Text(product)) if classes.contains(product)))
        };
        let instances = self.instances.iter().enumerate().filter(|(index, instance)| orders(self.resolve(*index), &instance.class, &instance.attributes.rows)).map(|(_, instance)| instance.name.clone());
        let of_classes = self.classes.iter().filter(|class| orders(self.resolve_class(&class.name), &class.name, &class.attributes.rows)).map(|class| class.name.clone());
        instances.chain(of_classes).collect()
    }

    /// Whether an order of a Source with these resolved attributes may wait for its start, so that only
    /// a run knows how many MUs an hour it makes.
    pub(crate) fn waits_for_starts(&self, source: &Resolved) -> bool {
        let Some((columns, list)) = source.attributes.orders.as_deref().and_then(|orders| self.read_orders(orders)) else { return false };
        columns.start.is_some_and(|start| list.attributes.rows.iter().flat_map(|rows| rows.iter()).any(|row| cell(row, start).is_some()))
    }

    /// Every MU class an order of the model's Sources can be of, whether one is now or code or a user
    /// adds it during a run, in the order of `mu_classes`. Empty without a Source that works off a list.
    pub(crate) fn order_products(&self) -> Vec<&str> {
        let mut of: Vec<String> = Vec::new();
        for index in 0..self.instances.len() {
            let Some(list) = self.orders_of(index) else { continue };
            if let Some((columns, _)) = self.read_orders(&self.instances[list].name)
                && !of.contains(&columns.product_class)
            {
                of.push(columns.product_class);
            }
        }
        if of.is_empty() {
            return Vec::new();
        }
        self.mu_classes().into_iter().filter(|class| of.iter().any(|of| of == class || self.is_of_class(class, of))).collect()
    }

    /// The attributes the MUs a Source's order list can be of have: the classes' it may name.
    pub(crate) fn attributes_of_orders(&self, name: &str) -> Vec<crate::OwnAttribute> {
        let Some((columns, _)) = self.read_orders(name) else { return Vec::new() };
        let mut attributes: Vec<crate::OwnAttribute> = Vec::new();
        for class in self.mu_classes().into_iter().filter(|class| *class == columns.product_class || self.is_of_class(class, &columns.product_class)) {
            for attribute in self.mu_attributes_of(class) {
                if !attributes.iter().any(|known| known.name == attribute.name) {
                    attributes.push(attribute);
                }
            }
        }
        attributes
    }

    /// The order list `name` as the engine takes it for a Source, by the ids of the model's attributes.
    pub(crate) fn source_orders(&self, name: &str, table: crabsim::TableId, repeat: bool, ids: &AttributeTable) -> crabsim::SourceOrders {
        let list = self.resolve(self.order_list(name).expect("checked: a Source's orders are an order list")).expect("checked: every instance's chain of classes is sound");
        let columns = list.attributes.table_columns(list.built_in);
        let read = self.order_columns(&columns, ids).expect("checked: an order list has its columns");
        let values = read.values.iter().filter_map(|&at| Some((at as u32, ids.id(columns.columns[at].heading.text())?)));
        crabsim::SourceOrders { table, product: read.product as u32, count: read.count as u32, start: read.start.map(|start| start as u32), values: values.collect(), repeat }
    }

    /// Warnings about a Source's order list and the order lists themselves, each with its pointer, the
    /// name of its instance and the message: columns that look like giving the MUs something and don't,
    /// values for an attribute an order's class doesn't have, orders repeated that there are none of.
    pub(crate) fn order_warnings(&self) -> Vec<(String, &str, String)> {
        let mut warnings = Vec::new();
        let attributes = LazyLock::new(|| self.attribute_table());
        for (index, instance) in self.instances.iter().enumerate() {
            let Some(resolved) = self.resolve(index) else { continue };
            if resolved.built_in == "Source" && resolved.attributes.orders.is_none() && instance.attributes.repeat_orders == Some(true) {
                warnings.push((format!("/instances/{index}/attributes/repeat_orders"), instance.name.as_str(), "it has no `orders` to repeat: `repeat_orders` begins an order list again after its last order".into()));
            }
            if !self.is_order_list(&instance.class) {
                continue;
            }
            let columns = resolved.attributes.table_columns(resolved.built_in);
            let Ok(read) = self.order_columns(&columns, &attributes) else { continue };
            let at = |what: String| if instance.attributes.columns.is_some() { format!("/instances/{index}/attributes/columns/{what}") } else { format!("/instances/{index}") };
            let known: Vec<&str> = attributes.names.iter().map(String::as_str).filter(|name| self.mus_have(name)).collect();
            for (place, column) in columns.columns.iter().enumerate() {
                let Heading::Name(name) = &column.heading else { continue };
                if [PRODUCT, COUNT, START].contains(&name.as_str()) || read.values.contains(&place) {
                    continue;
                }
                if OF_THE_CLASS.contains(&name.as_str()) {
                    warnings.push((at(place.to_string()), instance.name.as_str(), format!("column `{name}` gives the MUs nothing: an order's MUs have the `{name}` of their class, and a column gives them attributes of your own only")));
                } else if let Some(meant) = crate::suggest::closest(name, known.iter().copied().chain((read.start.is_none()).then_some(START))) {
                    warnings.push((at(place.to_string()), instance.name.as_str(), format!("column `{name}` gives the MUs nothing: did you mean `{meant}`?")));
                }
            }
            // A value for an attribute its class doesn't have, told once for each class and column.
            let mut has: HashMap<&str, Vec<bool>> = HashMap::new();
            for (place, row) in resolved.attributes.rows.iter().flat_map(|rows| rows.iter()).enumerate().filter(|_| !read.values.is_empty()) {
                let Some(OwnValue::Text(product)) = cell(row, read.product) else { continue };
                let has = has.entry(product).or_insert_with(|| {
                    let own = self.mu_attributes_of(product);
                    read.values.iter().map(|&at| own.iter().any(|own| own.name == columns.columns[at].heading.text())).collect()
                });
                for (has, &column) in has.iter_mut().zip(&read.values).filter(|(has, _)| !**has) {
                    if cell(row, column).is_some() {
                        *has = true;
                        let name = columns.columns[column].heading.text();
                        let pointer = if instance.attributes.rows.is_some() { format!("/instances/{index}/attributes/rows/{place}/{column}") } else { format!("/instances/{index}") };
                        warnings.push((pointer, instance.name.as_str(), format!("row {} gives `{name}`, which MU class `{product}` doesn't have, so its MUs get nothing", place + 1)));
                    }
                }
            }
        }
        warnings
    }
}
