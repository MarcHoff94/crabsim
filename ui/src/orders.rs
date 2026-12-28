//! Order lists in the window (ADR 0044, spec issue 403, T15): which columns of a list say what, the
//! rows it is given filled so that a Source can work them off, who works it off, how far each
//! Source has come with it, and what of a Source goes when it is given orders. An order list is a
//! table ([`crate::tables`]) in everything else. Plain Rust with no egui types, so it is tested
//! without a window.

use crate::run_tables::Run;
use crate::tables::{cell, Cell, Edit, Names, Row};
use crabsim::time::format_time_exact;
use crabsim::{OrderProgress, OrderWait, TableId};
use crabsim_model::orders::{COUNT, PRODUCT, START};
use crabsim_model::scenario::{Changeable, Scenario};
use crabsim_model::tables::Columns;
use crabsim_model::{Attribute, Attributes, Model, OwnValue, Type, BUILT_IN_MU_CLASS};
use std::collections::{HashMap, HashSet};

/// The columns of an order list a Source reads its orders from, by their places, and who works it
/// off.
#[derive(Debug, Clone, PartialEq)]
pub struct Orders {
    pub product: usize,
    /// The MU class every product is one of.
    pub product_class: String,
    pub count: usize,
    pub start: Option<usize>,
    /// The Sources whose `orders` names it: none for a class of order lists, which `of_class` says.
    pub sources: Vec<String>,
    pub of_class: bool,
}

impl Orders {
    /// What the columns of an order list say. `None` where one is missing or of another type, which
    /// is a problem of the model.
    pub fn of(columns: &Columns) -> Option<Orders> {
        let place = |name: &str| columns.columns.iter().position(|column| column.heading.text() == name);
        let (product, count) = (place(PRODUCT)?, place(COUNT)?);
        let Type::Class(of) = &columns.columns[product].kind else { return None };
        Some(Orders { product, product_class: of.clone().unwrap_or_else(|| BUILT_IN_MU_CLASS.to_string()), count, start: place(START), sources: Vec::new(), of_class: true })
    }

    /// `cells` with the product and the count they lack, of those `which` names: the product of the
    /// row `before`, or the class every product is, and one MU.
    fn filled(&self, cells: &[Row], before: Option<&Row>, which: &[usize]) -> Row {
        let mut cells = cells.to_vec();
        for &column in which {
            let Some(empty) = cells.get_mut(column).filter(|cell| cell.is_none()) else { continue };
            *empty = Some(if column == self.count {
                OwnValue::Number(1.0)
            } else {
                let same = before.and_then(|row| cell(std::slice::from_ref(row), false, Cell { row: 0, column })).cloned();
                same.unwrap_or_else(|| OwnValue::Text(self.product_class.clone()))
            });
        }
        Some(OwnValue::List(cells.into()))
    }

    /// A row added by hand after the row `before`, filled so that it is an order at once.
    pub fn new_row(&self, row: Row, before: Option<&Row>) -> Row {
        match &row {
            Some(OwnValue::List(cells)) => self.filled(cells, before, &[self.product, self.count]),
            _ => row,
        }
    }

    /// Fills the products or the counts of the rows a paste adds where it has none at all: one that
    /// only some of its lines leave out is a gap to be told, not to be filled.
    pub fn fill_pasted(&self, edit: &mut Edit, rows: &[Row]) {
        let Some((_, added)) = &mut edit.add else { return };
        let missing = |column: &usize| (0..added.len()).all(|row| cell(added, false, Cell { row, column: *column }).is_none());
        let which: Vec<usize> = [self.product, self.count].into_iter().filter(missing).collect();
        if which.is_empty() {
            return;
        }
        for row in added {
            if let Some(OwnValue::List(cells)) = row {
                *row = self.filled(cells, rows.last(), &which);
            }
        }
    }

    /// What is wrong with an edit before it is asked for: an order left without its product or count,
    /// at which a Source would wait for good, or for fewer than none. `rows` is how many there are.
    pub fn refused(&self, edit: &Edit, rows: usize) -> Option<String> {
        let wrong = |column: usize, value: Option<&OwnValue>| match value {
            None if column == self.product => Some(format!("An order needs its {PRODUCT}, the MU class to make")),
            None if column == self.count => Some(format!("An order needs its {COUNT}, how many MUs to make")),
            Some(OwnValue::Number(count)) if column == self.count && *count < 0.0 => Some(format!("An order is for 0 MUs or more, not {count}")),
            _ => None,
        };
        if let Some((_, why)) = edit.set.iter().find_map(|(at, value)| Some((at, wrong(at.column, value.as_ref())?))) {
            let emptied = edit.set.iter().all(|(_, value)| value.is_none());
            return Some(if emptied { format!("{why}. Remove row takes the whole order out") } else { why });
        }
        let (before, added) = edit.add.as_ref()?;
        let place = |row: usize| (*before).min(rows) + row + 1;
        let mut lacking = (0..added.len()).filter_map(|row| [self.product, self.count].into_iter().find_map(|column| Some((row, wrong(column, cell(added, false, Cell { row, column }))?))));
        let (row, why) = lacking.next()?;
        let more = lacking.count();
        let more = if more > 0 { format!(", and so with {more} more") } else { String::new() };
        Some(if added.len() == 1 { why } else { format!("{why}: row {} would have none{more}", place(row)) })
    }
}

/// The Sources that work off the order list called `list`, in file order.
pub fn sources_of(model: &Model, list: &str) -> Vec<String> {
    worked_off_by(model).remove(list).unwrap_or_default()
}

/// The Sources that work off each order list, in file order.
fn worked_off_by(model: &Model) -> HashMap<String, Vec<String>> {
    // Each class is looked at once, however many objects it has.
    let mut known: HashMap<&str, bool> = HashMap::new();
    let is_source = |class: &'_ str| model.chain(class).is_some_and(|(_, built_in)| built_in == "Source");
    let mut lists: HashMap<String, Vec<String>> = HashMap::new();
    for (index, instance) in model.instances.iter().enumerate() {
        if *known.entry(instance.class.as_str()).or_insert_with_key(|class| is_source(class))
            && let Some(list) = model.resolve(index).and_then(|resolved| resolved.attributes.orders)
        {
            lists.entry(list).or_default().push(instance.name.clone());
        }
    }
    lists
}

/// Who works off which order list in the scenarios that give Sources another one. Worked out away
/// from the drawing thread, since each scenario is a model of its own.
#[derive(Debug, Clone, Default)]
pub struct InScenarios {
    /// Each such scenario with its lists' Sources.
    scenarios: Vec<(String, HashMap<String, Vec<String>>)>,
    in_model: HashMap<String, Vec<String>>,
}

impl InScenarios {
    /// Whether a scenario of `model` gives a Source another list.
    pub fn any(model: &Model) -> bool {
        model.scenarios.iter().any(changes_orders)
    }

    pub fn of(model: &Model) -> InScenarios {
        // Without its expectations, as `Facts::worked_out`.
        let mut bare = model.clone();
        bare.expectations.clear();
        bare.requests.clear();
        let sources = |scenario: &Scenario| Some((scenario.name.clone(), worked_off_by(&bare.in_scenario(&scenario.name)?.ok()?.model)));
        InScenarios { scenarios: model.scenarios.iter().filter(|scenario| changes_orders(scenario)).filter_map(sources).collect(), in_model: worked_off_by(model) }
    }

    /// Who works `list` off in `scenario`, where the scenario changes that.
    pub fn in_one<'s>(&'s self, scenario: &str, list: &'s str) -> Option<&'s [String]> {
        self.others(list).find(|(name, _)| *name == scenario).map(|(_, sources)| sources)
    }

    /// The scenarios in which others work `list` off than in the model, each with its Sources.
    pub fn others<'s>(&'s self, list: &'s str) -> impl Iterator<Item = (&'s str, &'s [String])> {
        let of = |lists: &'s HashMap<String, Vec<String>>| lists.get(list).map(Vec::as_slice).unwrap_or_default();
        self.scenarios.iter().map(move |(name, lists)| (name.as_str(), of(lists))).filter(move |(_, sources)| *sources != of(&self.in_model))
    }
}

fn changes_orders(scenario: &Scenario) -> bool {
    scenario.changes.iter().any(|row| row.attribute == Changeable::Of(Attribute::Orders))
}

/// Whether changing this attribute can take others off with it.
pub fn takes_others(attribute: &str) -> bool {
    matches!(attribute, "orders" | "mu_class")
}

/// The attributes `own` sets that go as `attribute` is given a value on the same object or class: a
/// Source's orders say what it makes and how many, so they take the place of its `mu_class` and
/// `limit`, and an MU class that of its orders. A model has only one of the two at one place. As it
/// is `taken_off` instead, orders that no class gives either leave nothing to repeat.
pub fn given_up(attribute: &str, taken_off: bool, own: &Attributes, class_gives_orders: impl FnOnce() -> bool) -> Vec<Attribute> {
    let gone: &[Attribute] = match (attribute, taken_off) {
        ("orders", false) => &[Attribute::MuClass, Attribute::Limit],
        ("mu_class", false) => &[Attribute::Orders, Attribute::RepeatOrders],
        ("orders", true) if own.repeat_orders.is_some() && !class_gives_orders() => &[Attribute::RepeatOrders],
        _ => &[],
    };
    gone.iter().copied().filter(|&attribute| own.is_set(attribute)).collect()
}

/// How far a Source is with its orders during a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub source: String,
    /// The order list, by name.
    pub list: String,
    /// The row of the order it is at, from 0: none past the last.
    pub row: Option<u32>,
    /// That order and how much of it is made: `row 3, Door: 12 of 20 begun`, the MU it is making counted.
    pub at: String,
    /// What it waits for, while it does.
    pub waits: Option<String>,
}

impl Progress {
    fn of(run: &Run, progress: &OrderProgress) -> Option<Progress> {
        let named = |id: u32| run.model.instances.get(id as usize).map(|instance| instance.name.clone());
        let table = run.table(progress.table)?;
        let at = match progress.row {
            None => "past the last order".to_string(),
            Some(row) => {
                let column = table.rows.shape().columns().iter().position(|column| column.label == PRODUCT);
                let product = column.map(|column| run.shown(&table.rows, Cell { row: row as usize, column })).filter(|product| !product.is_empty());
                let product = product.map_or_else(String::new, |product| format!(", {product}"));
                let count = progress.count.map_or_else(String::new, |count| format!(" of {}", crate::value_types::number(count)));
                format!("row {}{product}: {}{count} begun", row + 1, progress.made)
            }
        };
        let waits = progress.waiting.map(|wait| match wait {
            OrderWait::Start(start) => format!("Waits for its start at {}", format_time_exact(start)),
            OrderWait::Incomplete => format!("Waits until this order has its {PRODUCT} and {COUNT}"),
            OrderWait::Order => "Waits for another order: it has made all there are".to_string(),
        });
        Some(Progress { source: named(progress.source)?, list: named(table.object?)?, row: progress.row, at, waits })
    }

    /// How far the Source `id` is, if it works off orders.
    pub fn of_source(run: &Run, id: u32) -> Option<Progress> {
        run.state.orders.iter().find(|progress| progress.source == id).and_then(|progress| Progress::of(run, progress))
    }

    /// How far the Sources working off the run's table `id` are, `most` of them, and how many more
    /// there are.
    pub fn of_list(run: &Run, id: TableId, most: usize) -> (Vec<Progress>, usize) {
        let here = || run.state.orders.iter().filter(|progress| progress.table == id);
        (here().take(most).filter_map(|progress| Progress::of(run, progress)).collect(), here().count().saturating_sub(most))
    }
}

/// The rows of the run's table `id` that Sources are at.
pub fn rows_at(run: &Run, id: TableId) -> HashSet<usize> {
    run.state.orders.iter().filter(|progress| progress.table == id).filter_map(|progress| Some(progress.row? as usize)).collect()
}

/// The first order of a new list for a Source: what it makes now, as many as its limit.
pub fn first_order(attributes: &Attributes) -> Row {
    let product = attributes.mu_class.clone().unwrap_or_else(|| BUILT_IN_MU_CLASS.to_string());
    let count = attributes.limit.map_or(1.0, |limit| limit as f64);
    Some(OwnValue::List([Some(OwnValue::Text(product)), Some(OwnValue::Number(count)), None].into()))
}

/// The MU classes the orders of the list called `name` can be of, all that its Product column takes.
/// Empty where there is no such list or it has no such column.
pub fn products(model: &Model, name: &str) -> Vec<String> {
    let Some(index) = model.instances.iter().position(|instance| instance.name == name) else { return Vec::new() };
    let Some(resolved) = model.resolve(index).filter(|_| model.is_order_list(&model.instances[index].class)) else { return Vec::new() };
    Orders::of(&resolved.attributes.table_columns(resolved.built_in)).map_or_else(Vec::new, |orders| classes_of(model, &orders.product_class))
}

/// `class` and every MU class derived from it.
fn classes_of(model: &Model, class: &str) -> Vec<String> {
    Names::new(model).offered(&Type::Class(Some(class.to_string()))).iter().map(|entry| entry.value.clone()).collect()
}

/// The attributes of the user's own that a column of an order list can give each MU, those of every
/// class its products can be of, each with its type.
pub fn attributes_to_give(model: &Model, orders: &Orders) -> Vec<(String, Type)> {
    let mut found: Vec<(String, Type)> = Vec::new();
    for own in classes_of(model, &orders.product_class).iter().flat_map(|class| model.mu_attributes_of(class)) {
        if !found.iter().any(|(name, _)| *name == own.name) {
            found.push((own.name, own.kind));
        }
    }
    found
}
