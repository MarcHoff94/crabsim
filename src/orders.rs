//! Sources working off an order list (ADR 0044, spec issue 403 T13): a table whose rows say which
//! MU class, how many and from when, in the order of the rows.
//!
//! How far each Source has come lies here, beside the tables, since code and users change the rows
//! while it works them off: a row deleted before its order moves its place up. A Source without an
//! order list never comes here: one with a list has a limit of 0 (`Source::limit`), so it leaves
//! the path every Source takes at the check for its limit, which each makes anyway.
//!
//! The rows are read afresh for each MU, so a count or a product changed holds from the next MU on.
//! An order without its product or count, as a user leaves one half typed during a run, isn't one
//! yet: the Source waits there until it has both. Code can't leave one so (`Orders::refuses`).

use crate::attributes::AttributeId;
use crate::flows::MuKindId;
use crate::tables::{ClassId, ClassTree, Contents, TableId};
use crate::time::SimTime;
use std::sync::Arc;

/// The order list a Source works off, and which of its columns say what, by their places.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceOrders {
    pub table: TableId,
    /// The MU class of the order's MUs, a column of type `Class`.
    pub product: u32,
    /// How many MUs, a column of type `Int`. Less than one makes none.
    pub count: u32,
    /// The time from which the order may begin, a column of type `Time`. Where it is empty or past,
    /// the order begins as soon as the one before is done.
    pub start: Option<u32>,
    /// The columns giving each MU of the order a value of its attribute, where their cell has one
    /// and its class the attribute. It goes before the Source's own value (`set_source_values`).
    pub values: Vec<(u32, AttributeId)>,
    /// Whether it begins again with the first order after the last.
    pub repeat: bool,
}

/// How far a Source has come with its order list, as the run's state reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderProgress {
    pub source: u32,
    pub table: TableId,
    /// The row of the order it is at, from 0, `None` past the last. An order stays the one it is at
    /// until the next begins.
    pub row: Option<u32>,
    /// How many MUs of that order it has made.
    pub made: u32,
    /// How many the order is for, if it says.
    pub count: Option<f64>,
    /// What it waits for, if it has no MU for that.
    pub waiting: Option<OrderWait>,
}

/// What a Source without an MU waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderWait {
    /// The order's start.
    Start(SimTime),
    /// The order's product or count, which its row doesn't have.
    Incomplete,
    /// Another order: it has made all there are.
    Order,
}

/// What a Source without an MU does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    /// Makes an MU of this kind.
    Make(MuKindId),
    /// Looks again after this long.
    LookAfter(SimTime),
    /// Waits until its order list changes, or it looks at a time already queued.
    Wait,
}

/// A Source and its order list.
#[derive(Debug, Clone)]
struct Working {
    source: u32,
    orders: Arc<SourceOrders>,
    /// The row of its order, one past the last if that was deleted.
    row: u32,
    /// How many of the order's MUs it has made.
    made: u32,
    /// Whether it has no MU because there was no order for one.
    waits: bool,
    /// When the earliest event queued for it to look again at a start comes.
    due: Option<SimTime>,
    /// Whether an event is queued now for it to look at the list, which changed.
    woken: bool,
}

/// Every Source working off an order list, by id.
#[derive(Debug, Clone, Default)]
pub(crate) struct Orders {
    working: Vec<Working>,
    /// By `ClassId`: the MU kind of the class's MUs.
    kinds: Arc<Vec<Option<MuKindId>>>,
    /// The Sources to wake, their lists having changed (`take_woken`).
    to_wake: Vec<u32>,
}

/// Where the rows of an order say to go from here.
enum Step {
    Make,
    At(SimTime),
    Rest,
}

impl SourceOrders {
    fn count_at(&self, rows: &Contents, row: u32) -> Option<f64> {
        rows.cell(self.count, row)
    }

    /// Its start, in the milliseconds a cell of type `Time` holds.
    fn start_at(&self, rows: &Contents, row: u32) -> Option<SimTime> {
        rows.cell(self.start?, row).map(|start| SimTime::from_millis(start as u64))
    }

    fn is_complete(&self, rows: &Contents, row: u32) -> bool {
        rows.cell(self.product, row).is_some() && self.count_at(rows, row).is_some()
    }
}

impl Working {
    /// Goes on to the order the next MU is of. The last order stays the one it is at once it is
    /// done, so raising its count goes on with it.
    fn next(&mut self, rows: &Contents, now: SimTime) -> Step {
        let mut again = self.orders.repeat;
        loop {
            if self.row < rows.rows() {
                if !self.orders.is_complete(rows, self.row) {
                    return Step::Rest;
                }
                if self.orders.count_at(rows, self.row).is_some_and(|count| f64::from(self.made) < count) {
                    // Begun, its start is past, whatever it says by now.
                    return match self.orders.start_at(rows, self.row).filter(|&start| self.made == 0 && start > now) {
                        Some(start) => Step::At(start),
                        None => Step::Make,
                    };
                }
                if self.row + 1 < rows.rows() {
                    self.row += 1;
                    self.made = 0;
                    continue;
                }
            }
            // Once through the list only, which may have no order that makes an MU.
            if !std::mem::take(&mut again) || rows.rows() == 0 {
                return Step::Rest;
            }
            self.row = 0;
            self.made = 0;
        }
    }

    /// These rows were deleted, given in order: its order moves up by those before it, and if it was
    /// one of them, the next that is left is its order now.
    fn deleted(&mut self, rows: &[u32]) {
        let before = rows.partition_point(|&row| row < self.row);
        if rows.get(before) == Some(&self.row) {
            self.made = 0;
        }
        self.row -= before as u32;
    }

    /// So many rows were inserted before this one, or after the last, of the table that had `had`.
    /// It stays at its order, so what came in before that isn't made. Past the last order, one
    /// appended is its next.
    fn inserted(&mut self, at: u32, rows: u32, had: u32) {
        if at < self.row || (at == self.row && self.row < had) {
            self.row += rows;
        }
    }

    fn report(&self, rows: &Contents) -> OrderProgress {
        let row = Some(self.row).filter(|&row| row < rows.rows());
        let count = row.and_then(|row| self.orders.count_at(rows, row));
        let waiting = self.waits.then(|| match row {
            Some(row) if !self.orders.is_complete(rows, row) => OrderWait::Incomplete,
            Some(row) if count.is_some_and(|count| f64::from(self.made) < count) => self.orders.start_at(rows, row).map_or(OrderWait::Order, OrderWait::Start),
            _ => OrderWait::Order,
        });
        OrderProgress { source: self.source, table: self.orders.table, row, made: self.made, count, waiting }
    }
}

impl Orders {
    /// These Sources, by id, each at the first order of its list.
    pub(crate) fn new(orders: &[(u32, Arc<SourceOrders>)], classes: &ClassTree) -> Orders {
        debug_assert!(orders.is_sorted_by_key(|(source, _)| *source));
        if orders.is_empty() {
            return Orders::default();
        }
        let mut kinds = vec![None; classes.names.len()];
        for (kind, &class) in classes.mu_kinds.iter().enumerate() {
            if let Some(slot) = kinds.get_mut(class as usize) {
                slot.get_or_insert(kind as MuKindId);
            }
        }
        let working = orders.iter().map(|(source, orders)| Working { source: *source, orders: orders.clone(), row: 0, made: 0, waits: false, due: None, woken: false }).collect();
        Orders { working, kinds: Arc::new(kinds), to_wake: Vec::new() }
    }

    /// Each Source at the first order again.
    pub(crate) fn begin_again(&mut self) {
        for own in &mut self.working {
            *own = Working { source: own.source, orders: own.orders.clone(), row: 0, made: 0, waits: false, due: None, woken: false };
        }
        self.to_wake.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.working.is_empty()
    }

    fn of(&mut self, source: u32) -> Option<&mut Working> {
        let at = self.working.binary_search_by_key(&source, |own| own.source).ok()?;
        Some(&mut self.working[at])
    }

    /// The table a Source works off.
    pub(crate) fn table_of(&mut self, source: u32) -> Option<TableId> {
        self.of(source).map(|own| own.orders.table)
    }

    /// What the Source, without an MU, does now, its list having these rows.
    pub(crate) fn next(&mut self, source: u32, rows: &Contents, now: SimTime) -> Next {
        let kinds = self.kinds.clone();
        let Some(own) = self.of(source) else { return Next::Wait };
        let step = own.next(rows, now);
        own.waits = !matches!(step, Step::Make);
        match step {
            Step::Make => {
                let product = rows.cell(own.orders.product, own.row).expect("the order is complete");
                own.made += 1;
                Next::Make(kinds.get(product as usize).copied().flatten().expect("a class without MUs is refused as it is set"))
            }
            // An event queued for an earlier time looks again then.
            Step::At(start) if own.due.is_none_or(|due| start < due) => {
                own.due = Some(start);
                Next::LookAfter(start.saturating_sub(now))
            }
            Step::At(_) | Step::Rest => Next::Wait,
        }
    }

    /// The attributes the order of the MU just made gives it.
    pub(crate) fn values<'a>(&'a mut self, source: u32, rows: &'a Contents) -> impl Iterator<Item = (AttributeId, f64)> + 'a {
        self.of(source).into_iter().flat_map(|own| own.orders.values.iter().filter_map(|&(column, attribute)| Some((attribute, rows.cell(column, own.row)?))))
    }

    /// An event for the Source to look at its list has come: whether it still waits.
    pub(crate) fn looks(&mut self, source: u32, now: SimTime) -> bool {
        let Some(own) = self.of(source) else { return false };
        own.woken = false;
        own.due = own.due.filter(|&due| due > now);
        own.waits
    }

    pub(crate) fn waits(&mut self, source: u32) -> bool {
        self.of(source).is_some_and(|own| own.waits)
    }

    // ---- As a table's rows change ----

    /// Why this value can't stand in this column, as an order's product or count: a class without
    /// MUs, or by code no value.
    pub(crate) fn refuses(&self, table: TableId, column: u32, value: f64, by_code: bool, classes: &ClassTree) -> Option<String> {
        for own in self.working.iter().filter(|own| own.orders.table == table) {
            let of_product = column == own.orders.product;
            if value.is_nan() {
                if by_code && (of_product || column == own.orders.count) {
                    return Some(format!("an order needs its {}", if of_product { "product" } else { "count" }));
                }
            } else if of_product && self.kinds.get(value as usize).copied().flatten().is_none() {
                return Some(format!("the model has no MUs of class \"{}\" a Source could make", classes.name(value as ClassId).unwrap_or_default()));
            }
        }
        None
    }

    /// These rows of the table were deleted, given in order.
    pub(crate) fn deleted(&mut self, table: TableId, rows: &[u32]) {
        for own in self.working.iter_mut().filter(|own| own.orders.table == table) {
            own.deleted(rows);
        }
    }

    /// So many rows were inserted before the row at `at` of the table, which had `had` rows.
    pub(crate) fn inserted(&mut self, table: TableId, at: u32, rows: u32, had: u32) {
        for own in self.working.iter_mut().filter(|own| own.orders.table == table) {
            own.inserted(at, rows, had);
        }
    }

    /// The table's rows were put in this order: each Source stays at its order, wherever that is now.
    pub(crate) fn reordered(&mut self, table: TableId, order: &[u32]) {
        for own in self.working.iter_mut().filter(|own| own.orders.table == table) {
            if let Some(at) = order.iter().position(|&row| row == own.row) {
                own.row = at as u32;
            }
        }
    }

    /// The row of the order a Source is at, one past the last if it is past them all.
    pub(crate) fn row_of(&self, source: u32) -> Option<u32> {
        let at = self.working.binary_search_by_key(&source, |own| own.source).ok()?;
        Some(self.working[at].row)
    }

    /// The table has this many rows now, all of them given anew: each Source goes on at the row of
    /// the same number, or waits for the next one appended.
    pub(crate) fn replaced(&mut self, table: TableId, rows: u32) {
        for own in self.working.iter_mut().filter(|own| own.orders.table == table && own.row >= rows) {
            own.row = rows;
            own.made = 0;
        }
    }

    /// The table's rows changed: the Sources waiting for one of them are to be woken.
    pub(crate) fn changed(&mut self, table: TableId) {
        for own in self.working.iter_mut().filter(|own| own.orders.table == table && own.waits && !own.woken) {
            own.woken = true;
            self.to_wake.push(own.source);
        }
    }

    /// The Sources to queue an event for now, their lists having changed.
    pub(crate) fn take_woken(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.to_wake)
    }

    /// Each Source's progress, `rows` giving a table's.
    pub(crate) fn report<'a>(&self, rows: impl Fn(TableId) -> &'a Contents) -> Vec<OrderProgress> {
        self.working.iter().map(|own| own.report(rows(own.orders.table))).collect()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.working.len() * size_of::<Working>()
    }
}
