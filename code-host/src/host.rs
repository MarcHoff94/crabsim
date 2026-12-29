//! What code can do during a call, in plain Rust: the interface's reads and actions over the
//! engine's `HookRun`. The WebAssembly imports and the native guest both come here, so a module
//! behaves the same run either way.

use crate::{Binding, KeptLog, LogLine, Shared, Value};
use crabsim::hooks::{CallKind, HookCall};
use crabsim::statistics::MachineState;
use crabsim::search::{ColumnBy, ColumnFigure, SortBy, Term};
use crabsim::{TableError, TableErrorKind, HookRun, ObjectKind, Readout, SimTime, TriggerPoint, Type};
use crabsim::figures::Figure;
use crabsim::rules::{RuleScope, StateName};

/// A call in progress: the run, the bound function and the call, and what the code has been
/// refused last.
pub struct Host<'h, 'r> {
    run: &'h mut HookRun<'r>,
    shared: &'h Shared,
    binding: &'h Binding,
    call: &'h HookCall,
    random: &'h mut Vec<Option<u64>>,
    /// The log lines the run keeps, if it keeps any.
    kept: &'h mut KeptLog,
    /// Why the last action was refused, for the code to read.
    refusal: String,
    /// What it was about (`refusal_kind`).
    refusal_kind: i32,
    /// The rows the last search for all of them found, for the code to read.
    found: Vec<u32>,
    /// The value the function gave back, if it gave one (addition 3).
    given: Option<Given>,
}

/// A value a function gave back, as its type passes it: a time in milliseconds, a bool as 1 or 0
/// and an object's id as whole numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Given {
    Int(i64),
    Float(f64),
}

/// An object's kind as the interface numbers it.
pub fn kind_code(kind: ObjectKind) -> i32 {
    match kind {
        ObjectKind::Source => 0,
        ObjectKind::Station => 1,
        ObjectKind::Buffer => 2,
        ObjectKind::Drain => 3,
        ObjectKind::Conveyor => 4,
        ObjectKind::CrossConveyor => 5,
        ObjectKind::Table => 6,
    }
}

/// What an object is doing, as the interface numbers it.
pub fn state_code(state: MachineState) -> i32 {
    state_name_code(StateName::of(state))
}

/// A state as the interface numbers it: waiting for parts is 8 from addition 2 on, which a module
/// built before reads as idle, as it did.
pub fn state_name_code(state: StateName) -> i32 {
    match state {
        StateName::Idle => 0,
        StateName::Busy => 1,
        StateName::Blocked => 2,
        StateName::Receiving => 3,
        StateName::Failed => 4,
        StateName::Paused => 5,
        StateName::Loading => 6,
        StateName::Unloading => 7,
        StateName::WaitingForParts => 8,
    }
}

/// The figures code can read from an object's statistics, by number.
pub mod statistic {
    pub const BUSY_SHARE: i32 = 0;
    pub const BLOCKED_SHARE: i32 = 1;
    pub const IDLE_SHARE: i32 = 2;
    pub const FAILED_SHARE: i32 = 3;
    pub const PAUSED_SHARE: i32 = 4;
    pub const MUS_IN: i32 = 5;
    pub const MUS_OUT: i32 = 6;
    pub const MEAN_CONTENTS: i32 = 7;
    pub const MUS_PER_HOUR: i32 = 8;
}

/// What the last action refused was about, by number (`Host::refusal_kind`, addition 5).
pub mod refusal_kind {
    pub const NONE: i32 = 0;
    pub const OTHER: i32 = 1;
    pub const NO_COLUMN: i32 = 2;
    pub const NO_ROW: i32 = 3;
    pub const WRONG_TYPE: i32 = 4;
    pub const TAKEN_ENTRY: i32 = 5;
    /// Addition 6.
    pub const NO_FILE: i32 = 6;
    pub const BAD_FILE: i32 = 7;
    pub const NOT_ALLOWED: i32 = 8;
}

/// The figures of a column, by number (`Host::column_figure`).
pub mod column_figure {
    pub const SUM: i32 = 0;
    pub const MIN: i32 = 1;
    pub const MAX: i32 = 2;
    pub const MEAN: i32 = 3;
}

/// What a function that gives a row or a number says where there is none, and where it was refused.
pub const NONE_FOUND: i32 = -1;
pub const REFUSED: i32 = -2;

/// What an entry is that code finds a row by, by number (`Host::row_of`).
pub mod entry {
    pub const VALUE: i32 = 0;
    pub const OBJECT: i32 = 1;
    pub const CLASS: i32 = 2;
}

impl<'h, 'r> Host<'h, 'r> {
    pub(crate) fn new(
        run: &'h mut HookRun<'r>,
        shared: &'h Shared,
        binding: &'h Binding,
        call: &'h HookCall,
        random: &'h mut Vec<Option<u64>>,
        kept: &'h mut KeptLog,
    ) -> Host<'h, 'r> {
        Host { run, shared, binding, call, random, kept, refusal: String::new(), refusal_kind: refusal_kind::NONE, found: Vec::new(), given: None }
    }

    /// Every object's name, by its id.
    pub(crate) fn names(&self) -> &'h [String] {
        &self.shared.names
    }

    /// Takes the log lines the run kept so far, for a debugger's stop.
    pub(crate) fn take_log_lines(&mut self) -> Vec<LogLine> {
        std::mem::take(&mut self.kept.lines)
    }

    /// The call and the run, for a debugger's stop.
    pub(crate) fn call_and_run(&mut self) -> (&HookCall, &mut HookRun<'r>) {
        (self.call, &mut *self.run)
    }

    // Reading.

    /// The simulation time now, in milliseconds.
    pub fn now(&self) -> i64 {
        self.run.time().as_millis() as i64
    }

    pub fn object_count(&self) -> u32 {
        self.run.object_count()
    }

    /// The object's kind (`kind_code`), or -1 if there is no such object.
    pub fn object_kind(&self, object: u32) -> i32 {
        self.shared.kinds.get(object as usize).map_or(-1, |&kind| kind_code(kind))
    }

    pub fn object_name(&self, object: u32) -> Option<&str> {
        self.shared.names.get(object as usize).map(String::as_str)
    }

    pub fn find_object(&self, name: &str) -> Option<u32> {
        self.shared.by_name.get(name).copied()
    }

    /// Its successors in exit order.
    pub fn successors(&self, object: u32) -> &[u32] {
        self.shared.successors.get(object as usize).map_or(&[], Vec::as_slice)
    }

    pub fn predecessors(&self, object: u32) -> &[u32] {
        self.shared.predecessors.get(object as usize).map_or(&[], Vec::as_slice)
    }

    /// A Station's process time now, in milliseconds.
    pub fn process_time(&mut self, object: u32) -> Option<i64> {
        let time = self.run.object(object)?.process_time();
        if self.run.notes_reads() {
            self.run.note_read(Readout::ProcessTime { object, time });
        }
        time.map(|time| time.as_millis() as i64)
    }

    /// What it is doing (`state_code`), or -1 if there is no such object.
    pub fn object_state(&mut self, object: u32) -> i32 {
        let Some(state) = self.run.glance(object).map(|glance| MachineState::of(glance.interrupted, &glance.process)) else { return -1 };
        if self.run.notes_reads() {
            self.run.note_read(Readout::State { object, state: StateName::of(state) });
        }
        state_code(state)
    }

    /// How many MUs it holds.
    pub fn mus_held(&mut self, object: u32) -> u32 {
        let held = self.run.glance(object).map_or(0, |glance| glance.held as u32);
        if self.run.notes_reads() {
            self.run.note_read(Readout::Figure { object, figure: Figure::Mus, scope: RuleScope::Now, value: Some(f64::from(held)) });
        }
        held
    }

    /// The MU it holds at this place, for a Buffer in the order they came in, for a conveyor front
    /// first.
    pub fn content(&mut self, object: u32, index: u32) -> Option<u32> {
        self.run.held_mu(object, index as usize).map(|mu| mu.id)
    }

    /// A figure of its statistics (`statistic`), NaN if it has none.
    pub fn statistic(&mut self, object: u32, which: i32) -> f64 {
        let Some(figures) = self.run.statistics(object) else {
            return f64::NAN;
        };
        let share = |time: SimTime| {
            let measured = figures.measured_time();
            if measured == SimTime::ZERO { f64::NAN } else { time.as_millis() as f64 / measured.as_millis() as f64 }
        };
        let (value, figure) = match which {
            statistic::BUSY_SHARE => (share(figures.time_busy), Figure::WorkingShare),
            statistic::BLOCKED_SHARE => (share(figures.time_blocked), Figure::BlockedShare),
            statistic::IDLE_SHARE => (share(figures.time_idle), Figure::IdleShare),
            statistic::FAILED_SHARE => (share(figures.time_failed), Figure::FailedShare),
            statistic::PAUSED_SHARE => (share(figures.time_paused), Figure::PausedShare),
            statistic::MUS_IN => (figures.mus_in as f64, Figure::MusIn),
            statistic::MUS_OUT => (figures.mus_out as f64, Figure::MusOut),
            statistic::MEAN_CONTENTS => (figures.average_contents().unwrap_or(f64::NAN), Figure::MeanMus),
            statistic::MUS_PER_HOUR => (figures.mus_per_hour().unwrap_or(f64::NAN), Figure::ThroughputPerHour),
            _ => return f64::NAN,
        };
        // What the code read goes into the decision record of the distribution it is answering.
        if self.run.notes_reads() {
            self.run.note_read(Readout::Figure { object, figure, scope: RuleScope::SinceStart, value: (!value.is_nan()).then_some(value) });
        }
        value
    }

    /// The MU this call is about, if it is this one: a copy, so it is there even where the MU is
    /// gone, such as in a Drain.
    fn call_mu(&self, mu: u32) -> Option<&crabsim::MoveableUnit> {
        match &self.call.kind {
            CallKind::Entry { mu: called, .. } | CallKind::Exit { mu: called, .. } | CallKind::Distribution { mu: called, .. } | CallKind::ProcessTime { mu: called, .. }
                if called.id == mu =>
            {
                Some(called)
            }
            CallKind::Changed { mu: Some(called), .. } if called.id == mu => Some(called),
            _ => None,
        }
    }

    /// The MU's kind, the place of its MU class in the model's list of MU kinds.
    pub fn mu_kind(&mut self, mu: u32) -> Option<u32> {
        if let Some(called) = self.call_mu(mu) {
            return Some(called.kind() as u32);
        }
        let holder = self.run.location(mu)?;
        (0..).map_while(|index| self.run.held_mu(holder, index)).find(|held| held.id == mu).map(|held| held.kind() as u32)
    }

    /// The name of the MU class an MU kind stands for.
    pub fn mu_class_name(&self, kind: u32) -> Option<&str> {
        self.shared.options.mu_classes.get(kind as usize).map(String::as_str)
    }

    /// The object holding the MU, if it is in the run.
    pub fn mu_location(&self, mu: u32) -> Option<u32> {
        self.run.location(mu)
    }

    /// An attribute's id by its name, an MU class's or an object's own (ADR 0036, ADR 0044), if
    /// the model has it.
    pub fn find_attribute(&self, name: &str) -> Option<u32> {
        self.shared.options.attributes.iter().position(|attribute| attribute == name).map(|at| at as u32)
    }

    /// The MU's value of an attribute, NaN if it isn't in the run or its class lacks it. Noted for
    /// the decision record as rules' reads are.
    pub fn mu_value(&mut self, mu: u32, attribute: u32) -> f64 {
        let Ok(attribute) = crabsim::AttributeId::try_from(attribute) else { return f64::NAN };
        let value = self.run.mu_value(mu, attribute);
        if self.run.notes_reads() {
            self.run.note_read(Readout::Attribute { attribute, value });
        }
        value.unwrap_or(f64::NAN)
    }

    /// The object's value of its own attribute (ADR 0044), NaN if it lacks it. Noted as an MU's is.
    pub fn object_value(&mut self, object: u32, attribute: u32) -> f64 {
        let Ok(attribute) = crabsim::AttributeId::try_from(attribute) else { return f64::NAN };
        let value = self.run.object_value(object, attribute);
        if self.run.notes_reads() {
            self.run.note_read(Readout::ObjectAttribute { object, attribute, value });
        }
        value.unwrap_or(f64::NAN)
    }

    /// The text a `String` attribute's value stands for.
    pub fn text(&self, value: u32) -> Option<&str> {
        self.run.text(f64::from(value))
    }

    /// The value that stands for a text, which the run keeps from now on if it is new, or none,
    /// refused, if it can't.
    pub fn text_value(&mut self, text: &str) -> Option<u32> {
        match self.run.text_value(text) {
            Ok(value) => Some(value as u32),
            Err(refusal) => {
                self.acted(Err(refusal));
                None
            }
        }
    }

    // Tables (addition 4, ADR 0044): columns and rows by their places, counted from 0.

    /// The table an object placed in the model is, if it is one.
    pub fn table_of(&self, object: u32) -> Option<u32> {
        self.run.tables()?.of_object(object)
    }

    /// How many rows and columns a table has now.
    pub fn table_size(&self, table: u32) -> Option<(u32, u32)> {
        self.run.table(table).map(|contents| (contents.rows(), contents.columns()))
    }

    /// The column headed by this name: a heading's own name, or an object's or a class's.
    pub fn column_named(&self, table: u32, name: &str) -> Option<u32> {
        self.run.table(table)?.shape().column_named(name)
    }

    /// The column headed by this object.
    pub fn column_of_object(&self, table: u32, object: u32) -> Option<u32> {
        self.run.table(table)?.shape().column_of_object(object)
    }

    /// The column headed by this class, or the nearest class above it that heads one.
    pub fn column_of_class(&self, table: u32, class: u32) -> Option<u32> {
        self.run.table(table)?.shape().column_of_class(class)
    }

    /// The column for the MU's class.
    pub fn column_of_mu(&mut self, table: u32, mu: u32) -> Option<u32> {
        let kind = crabsim::MuKindId::try_from(self.mu_kind(mu)?).ok()?;
        self.run.table(table)?.shape().column_of_mu(kind)
    }

    /// The row with this entry in the table's row index, a class's row standing for those derived
    /// from it that have none of their own. `what` says what the entry is (`entry`), and a row
    /// index of another kind has none, rather than the row of an object that shares a class's id.
    pub fn row_of(&self, table: u32, what: i32, entry: f64) -> Option<u32> {
        let contents = self.run.table(table)?;
        let shape = contents.shape();
        let holds = match shape.columns()[shape.row_index()? as usize].ty {
            Type::Object(_) => entry::OBJECT,
            Type::Class(_) => entry::CLASS,
            _ => entry::VALUE,
        };
        if what == holds { contents.row_of(entry) } else { None }
    }

    /// The row whose entry in the row index has this name: an object's, a class's, or a text.
    pub fn row_named(&self, table: u32, name: &str) -> Option<u32> {
        let contents = self.run.table(table)?;
        let shape = contents.shape();
        let entry = match &shape.columns()[shape.row_index()? as usize].ty {
            Type::Object(_) => f64::from(self.find_object(name)?),
            Type::Class(_) => f64::from(shape.classes().named(name)?),
            _ => self.run.find_text(name)?,
        };
        contents.row_of(entry)
    }

    /// The row for the MU's class.
    pub fn row_of_mu(&mut self, table: u32, mu: u32) -> Option<u32> {
        let kind = crabsim::MuKindId::try_from(self.mu_kind(mu)?).ok()?;
        self.run.table(table)?.row_of_mu(kind)
    }

    /// The value of a cell as the run holds it, NaN where it is empty or there is none. Noted for
    /// the decision record as an attribute's is.
    pub fn cell(&mut self, table: u32, column: u32, row: u32) -> f64 {
        self.run.cell(table, column, row).unwrap_or(f64::NAN)
    }

    /// A whole column, empty where there is none. It isn't noted for the decision record, which a
    /// long one would fill.
    pub fn column(&self, table: u32, column: u32) -> &[f64] {
        self.run.table(table).filter(|contents| column < contents.columns()).map_or(&[], |contents| contents.column(column))
    }

    /// A whole row, not noted either.
    pub fn row(&self, table: u32, row: u32) -> impl ExactSizeIterator<Item = f64> + '_ {
        let contents = self.run.table(table).filter(|contents| row < contents.rows());
        (0..contents.map_or(0, |contents| contents.columns())).map(move |column| contents.and_then(|contents| contents.cell(column, row)).unwrap_or(f64::NAN))
    }

    /// Sets a cell, NaN emptying it.
    pub fn set_cell(&mut self, table: u32, column: u32, row: u32, value: f64) -> bool {
        let outcome = self.run.set_cell(table, column, row, value);
        self.asked(outcome).is_some()
    }

    /// Appends a row, a value for each column.
    pub fn append_row(&mut self, table: u32, values: &[f64]) -> bool {
        let outcome = self.run.append_row(table, values);
        self.asked(outcome).is_some()
    }

    pub fn delete_row(&mut self, table: u32, row: u32) -> bool {
        let outcome = self.run.delete_row(table, row);
        self.asked(outcome).is_some()
    }

    /// Gives a table its class's rows again.
    pub fn restore_table(&mut self, table: u32) -> bool {
        let outcome = self.run.restore_table(table);
        self.asked(outcome).is_some()
    }

    // Searching and changing rows (addition 5, ADR 0047).

    /// The first row that matches from this one on, `NONE_FOUND` or `REFUSED`.
    pub fn find_row(&mut self, table: u32, from: u32, condition: &[Term<'_>]) -> i32 {
        let outcome = self.run.find_row(table, from, condition);
        self.asked(outcome).map_or(REFUSED, |row| row.map_or(NONE_FOUND, |row| row as i32))
    }

    /// How many rows match, or `REFUSED`.
    pub fn count_rows(&mut self, table: u32, condition: &[Term<'_>]) -> i32 {
        let outcome = self.run.count_rows(table, condition);
        self.asked(outcome).map_or(REFUSED, |count| count as i32)
    }

    /// Finds every row that matches, for `found_rows` to give, and says how many, or `REFUSED`.
    pub fn find_rows(&mut self, table: u32, condition: &[Term<'_>]) -> i32 {
        let outcome = self.run.find_rows(table, condition);
        self.found = self.asked(outcome).unwrap_or_default();
        if self.refusal_kind == refusal_kind::NONE { self.found.len() as i32 } else { REFUSED }
    }

    /// The rows the last `find_rows` found.
    pub fn found_rows(&self) -> &[u32] {
        &self.found
    }

    /// A figure of a column's cells (`column_figure`), NaN where all are empty or it was refused,
    /// which `refusal_kind` tells apart.
    pub fn column_figure(&mut self, table: u32, column: u32, which: i32) -> f64 {
        let outcome = match which {
            column_figure::SUM => Ok(ColumnFigure::Sum),
            column_figure::MIN => Ok(ColumnFigure::Min),
            column_figure::MAX => Ok(ColumnFigure::Max),
            column_figure::MEAN => Ok(ColumnFigure::Mean),
            _ => Err(crabsim::Refusal(format!("a column has no figure {which}: 0 sum, 1 least, 2 most, 3 mean")).into()),
        };
        let outcome = outcome.and_then(|figure| self.run.column_figure(table, ColumnBy::Place(column), figure));
        self.asked(outcome).flatten().unwrap_or(f64::NAN)
    }

    /// Inserts rows of `width` values before a row, or below 0 after the last.
    pub fn insert_rows(&mut self, table: u32, before: i32, width: u32, values: &[f64]) -> bool {
        let outcome = self.run.insert_rows(table, u32::try_from(before).ok(), width, values);
        self.asked(outcome).is_some()
    }

    /// Appends the rows of another table.
    pub fn copy_rows(&mut self, table: u32, from: u32) -> bool {
        let outcome = self.run.copy_rows(table, from);
        self.asked(outcome).is_some()
    }

    pub fn delete_rows(&mut self, table: u32, rows: Vec<u32>) -> bool {
        let outcome = self.run.delete_rows(table, rows);
        self.asked(outcome).is_some()
    }

    /// Deletes the rows from one up to another, that one left out, or below 0 to the last.
    pub fn delete_range(&mut self, table: u32, from: u32, to: i32) -> bool {
        let rows = self.run.table(table).map_or(0, |contents| contents.rows());
        let to = u32::try_from(to).unwrap_or(rows);
        // A row there isn't is enough to have all refused, without a list of so many.
        let which = if from.max(to) > rows { vec![from.max(to) - 1] } else { (from..to).collect() };
        self.delete_rows(table, which)
    }

    pub fn clear_table(&mut self, table: u32) -> bool {
        let outcome = self.run.clear_table(table);
        self.asked(outcome).is_some()
    }

    /// Sorts the rows, objects by their names.
    pub fn sort_table(&mut self, table: u32, by: &[SortBy<'_>]) -> bool {
        let names = &self.shared.names;
        let outcome = self.run.sort_table(table, by, &|object| names.get(object as usize).map(String::as_str));
        self.asked(outcome).is_some()
    }

    /// Deletes the first or last row and gives its cells: `None` where there is no row or it was
    /// refused, which `refusal_kind` tells apart.
    pub fn take_row(&mut self, table: u32, last: bool) -> Option<Vec<f64>> {
        let outcome = self.run.take_row(table, last);
        self.asked(outcome).flatten()
    }

    /// Replaces the rows with those of a CSV file, or without a name of the one the table remembers
    /// (addition 6).
    pub fn read_csv(&mut self, table: u32, file: Option<&str>) -> bool {
        let outcome = self.run.read_csv(table, file);
        self.asked(outcome).is_some()
    }

    /// Writes the rows into a CSV file, or without a name into the one the table remembers. The log
    /// says once if the table never writes files.
    pub fn write_csv(&mut self, table: u32, file: Option<&str>) -> bool {
        let outcome = self.run.write_csv(table, file);
        let done = self.asked(outcome);
        if let Some(Some(note)) = &done {
            self.log(note);
        }
        done.is_some()
    }

    /// The row of the order a Source is at in its order list, one past the last once it is past them
    /// all.
    pub fn current_order(&self, object: u32) -> Option<u32> {
        self.run.current_order(object)
    }

    /// What going through tables' rows since this was last asked costs in fuel: about what as many
    /// instructions take, an eighth of one a cell, or a byte of a CSV file.
    pub(crate) fn take_fuel(&mut self) -> u64 {
        self.run.take_looked().div_ceil(8)
    }

    /// A class's id by its name, its name by its id, and an MU's or an object's class.
    pub fn find_class(&self, name: &str) -> Option<u32> {
        self.run.tables()?.classes().named(name)
    }

    pub fn class_name(&self, class: u32) -> Option<&str> {
        self.run.tables()?.classes().name(class)
    }

    pub fn class_of_mu(&mut self, mu: u32) -> Option<u32> {
        let kind = crabsim::MuKindId::try_from(self.mu_kind(mu)?).ok()?;
        self.run.tables()?.classes().of_mu_kind(kind)
    }

    pub fn class_of_object(&self, object: u32) -> Option<u32> {
        self.run.tables()?.classes().objects.get(object as usize).copied()
    }

    /// Gives back a whole number, a bool, a time or an object (addition 3).
    pub fn give_int(&mut self, value: i64) {
        self.given = Some(Given::Int(value));
    }

    /// Gives back a number, a length, a speed, a share or an angle.
    pub fn give_float(&mut self, value: f64) {
        self.given = Some(Given::Float(value));
    }

    pub(crate) fn given(&self) -> Option<Given> {
        self.given
    }

    /// How many MUs the MU carries, and the one at a place in the load's order.
    pub fn load_count(&self, mu: u32) -> u32 {
        self.run.load_of(mu).len() as u32
    }

    pub fn load_mu(&self, mu: u32, at: u32) -> Option<u32> {
        self.run.load_of(mu).get(at as usize).map(|&(_, carried)| carried)
    }

    /// When the MU left its Source, in milliseconds, if this call is about it.
    pub fn mu_left_source(&self, mu: u32) -> Option<i64> {
        self.call_mu(mu).map(|called| called.left_source().as_millis() as i64)
    }

    /// This hook's parameter at this place, as a whole number: an int, a bool (1 or 0), a time in
    /// milliseconds or an object's id. 0 if it isn't one.
    pub fn param_int(&self, index: u32) -> i64 {
        match self.binding.values.get(index as usize) {
            Some(Value::Int(value)) => *value,
            Some(Value::Float(value)) => *value as i64,
            _ => 0,
        }
    }

    pub fn param_float(&self, index: u32) -> f64 {
        match self.binding.values.get(index as usize) {
            Some(Value::Float(value)) => *value,
            Some(Value::Int(value)) => *value as f64,
            _ => f64::NAN,
        }
    }

    /// The old value of the attribute an observer's call is about, or with `new` its new value,
    /// as a whole number: a bool 1 or 0, a time in milliseconds, a state its code (`state_code`),
    /// an MU attribute's value as the run holds it. 0 for any other call.
    pub fn change_int(&self, new: bool) -> i64 {
        use crabsim::Value;
        match self.change(new) {
            Some(Value::Bool(value)) => i64::from(value),
            Some(Value::Int(value)) => value,
            Some(Value::Time(time)) => time.as_millis() as i64,
            Some(Value::State(state)) => i64::from(state_name_code(state)),
            Some(Value::Number(value)) => value as i64,
            None => 0,
        }
    }

    /// As `change_int`, as a number: NaN for any other call.
    pub fn change_float(&self, new: bool) -> f64 {
        match self.change(new) {
            Some(crabsim::Value::Number(value)) => value,
            Some(_) => self.change_int(new) as f64,
            None => f64::NAN,
        }
    }

    /// As `change_int`, for a text attribute: the text its value is the place of. Empty for any
    /// other call.
    pub fn change_text(&self, new: bool) -> &str {
        match self.change(new) {
            Some(crabsim::Value::Number(value)) => self.run.text(value).unwrap_or(""),
            _ => "",
        }
    }

    fn change(&self, new: bool) -> Option<crabsim::Value> {
        match &self.call.kind {
            CallKind::Changed { old, new: now, .. } => Some(if new { *now } else { *old }),
            _ => None,
        }
    }

    pub fn param_text(&self, index: u32) -> &str {
        match self.binding.values.get(index as usize) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    /// The next random number in `[0, 1)` from the object's own stream for code, which comes from
    /// the run's seed and the object's stream (ADR 0012), apart from the numbers the object itself
    /// draws, so code asking for them changes none of the model's own.
    pub fn random(&mut self, object: u32) -> f64 {
        let Some(stream) = self.run.stream(object) else {
            return f64::NAN;
        };
        let seed = self.run.seed();
        let state = self.random[object as usize].get_or_insert_with(|| splitmix64(seed ^ splitmix64(stream ^ 0xC0DE_C0DE_C0DE_C0DE)));
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (splitmix64(*state) >> 11) as f64 / (1u64 << 53) as f64
    }

    // Acting.

    fn acted(&mut self, outcome: Result<(), crabsim::Refusal>) -> bool {
        self.asked(outcome.map_err(TableError::from)).is_some()
    }

    /// What was asked for, or none with why it was refused kept for the code.
    fn asked<T>(&mut self, outcome: Result<T, TableError>) -> Option<T> {
        match outcome {
            Ok(done) => {
                self.refusal_kind = refusal_kind::NONE;
                Some(done)
            }
            Err(TableError { kind, reason }) => {
                self.refusal = reason;
                self.refusal_kind = match kind {
                    TableErrorKind::NoColumn => refusal_kind::NO_COLUMN,
                    TableErrorKind::NoRow => refusal_kind::NO_ROW,
                    TableErrorKind::WrongType => refusal_kind::WRONG_TYPE,
                    TableErrorKind::TakenEntry => refusal_kind::TAKEN_ENTRY,
                    TableErrorKind::NoFile => refusal_kind::NO_FILE,
                    TableErrorKind::BadFile => refusal_kind::BAD_FILE,
                    TableErrorKind::NotAllowed => refusal_kind::NOT_ALLOWED,
                    TableErrorKind::Other => refusal_kind::OTHER,
                };
                None
            }
        }
    }

    /// What the last action was refused for (`refusal_kind`), `NONE` if it wasn't.
    pub fn refusal_kind(&self) -> i32 {
        self.refusal_kind
    }

    /// Why the last action was refused.
    pub fn refusal(&self) -> &str {
        &self.refusal
    }

    pub fn move_mu(&mut self, mu: u32, to: u32) -> bool {
        let outcome = self.run.move_mu(mu, to);
        self.acted(outcome)
    }

    /// `point`: 1 front, 2 booking point, 3 rear.
    pub fn place_mu(&mut self, mu: u32, to: u32, at: f64, point: i32) -> bool {
        let point = match point {
            1 => TriggerPoint::Front,
            2 => TriggerPoint::BookingPoint,
            3 => TriggerPoint::Rear,
            _ => {
                return self.acted(Err(crabsim::Refusal(format!(
                    "{point} isn't a trigger point: 1 front, 2 booking point, 3 rear"
                ))));
            }
        };
        let outcome = self.run.place_mu(mu, to, at, point);
        self.acted(outcome)
    }

    pub fn set_process_time(&mut self, object: u32, millis: i64) -> bool {
        let outcome = match u64::try_from(millis) {
            Ok(millis) => self.run.set_process_time(object, SimTime::from_millis(millis)),
            Err(_) => Err(crabsim::Refusal(format!("a process time can't be negative: {millis} ms"))),
        };
        self.acted(outcome)
    }

    pub fn set_work_time(&mut self, object: u32, mu: u32, millis: i64) -> bool {
        let outcome = match u64::try_from(millis) {
            Ok(millis) => self.run.set_work_time(object, mu, SimTime::from_millis(millis)),
            Err(_) => Err(crabsim::Refusal(format!("a work time can't be negative: {millis} ms"))),
        };
        self.acted(outcome)
    }

    pub fn set_mu_value(&mut self, mu: u32, attribute: u32, value: f64) -> bool {
        let outcome = match crabsim::AttributeId::try_from(attribute) {
            Ok(attribute) => self.run.set_mu_value(mu, attribute, value),
            Err(_) => Err(crabsim::Refusal(format!("the model has no attribute {attribute}"))),
        };
        self.acted(outcome)
    }

    pub fn set_object_value(&mut self, object: u32, attribute: u32, value: f64) -> bool {
        let outcome = match crabsim::AttributeId::try_from(attribute) {
            Ok(attribute) => self.run.set_object_value(object, attribute, value),
            Err(_) => Err(crabsim::Refusal(format!("the model has no attribute {attribute}"))),
        };
        self.acted(outcome)
    }

    /// `place`: a place on the carrier, or below 0 for its first free one.
    pub fn load_onto(&mut self, mu: u32, carrier: u32, place: i32) -> bool {
        let outcome = self.run.load_onto(mu, carrier, u32::try_from(place).ok());
        self.acted(outcome)
    }

    pub fn unload_to(&mut self, mu: u32, to: u32) -> bool {
        let outcome = self.run.unload_to(mu, to);
        self.acted(outcome)
    }

    pub fn pause(&mut self, object: u32, on: bool) -> bool {
        let outcome = self.run.pause(object, on);
        self.acted(outcome)
    }

    pub fn stop(&mut self, object: u32, on: bool) -> bool {
        let outcome = self.run.stop(object, on);
        self.acted(outcome)
    }

    /// Calls this hook's function again, with its parameters, `after` milliseconds from now, as a
    /// timer with `data`.
    pub fn call_at(&mut self, after: i64, data: u32) -> bool {
        let outcome = match u64::try_from(after) {
            Ok(after) => self.run.call_at(SimTime::from_millis(after), self.call.function, data),
            Err(_) => Err(crabsim::Refusal(format!("a timer can't go off in the past: {after} ms from now"))),
        };
        self.acted(outcome)
    }

    /// Logs a line, with the time, the hook's object and its function.
    pub fn log(&mut self, message: &str) {
        let keeps = self.shared.options.keep_log > 0;
        let shown = self.run.keeps_log_lines();
        if self.shared.options.log.is_none() && !keeps && !shown {
            return;
        }
        let at = match &self.call.kind {
            CallKind::Entry { object, .. } | CallKind::Exit { object, .. } | CallKind::Distribution { object, .. } | CallKind::ProcessTime { object, .. } | CallKind::Changed { object, .. } => Some(*object),
            _ => None,
        };
        if shown {
            self.run.log(at, &self.binding.name, message);
        }
        if self.shared.options.log.is_none() && !keeps {
            return;
        }
        let object = at.and_then(|object| self.object_name(object)).map(str::to_string);
        let module = &self.shared.library.modules[self.binding.module];
        let line = LogLine {
            time: self.run.time(),
            object,
            function: self.binding.name.clone(),
            module_hash: module.hash.clone(),
            message: message.to_string(),
        };
        if let Some(sink) = &self.shared.options.log {
            sink(&line);
        }
        if keeps {
            if self.kept.lines.len() < self.shared.options.keep_log {
                self.kept.lines.push(line);
            } else {
                self.kept.dropped += 1;
            }
        }
    }
}

fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
