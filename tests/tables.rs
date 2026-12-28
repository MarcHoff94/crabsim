//! Tables (ADR 0044) at the run's interface: read by lines and code by every kind of entry, changed
//! by code and by hand, put back by Reset or kept, shared by checkpoints, and the errors a cell
//! without a value or a row too many ends a run with.

use std::sync::Arc;

use crabsim::attributes::{AttributeId, SourceValue};
use crabsim::random_numbers::Distribution;
use crabsim::rules::{Action, Compare, Condition, LineTime, Operand, RuleLine, Rules, TimeLine, TimeRules};
use crabsim::search::{Against, ColumnBy, ColumnFigure, Comparison, SortBy, Term, ValueKind};
use crabsim::tables::{Column, ColumnAt, Contents, HeadedBy, RowAt, Shape, Sought, TableAt, Value, EMPTY};
use crabsim::{
    CallKind, ClassTree, Decision, FailureProfile, Hook, HookCall, HookError, HookRun, Hooks, Lifecycle, LiveSession, Lookup, ModelDescription, MuKind, ObjectHooks, ObjectKind,
    OccurrenceKind, OccurrenceType, Readout, Recording, RunError, RunState, SessionError, SessionOutput, SessionSettings, SetTo, SimTime, SimulationRun, TableDescription, TableEdit, TableError, TableErrorKind, TableId, Type,
};

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

/// A time as a cell holds it.
fn ms(secs: u64) -> f64 {
    secs as f64 * 1_000.0
}

fn never() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

// The classes: MU, of it Body and Lid, and of Body Sedan.
const MU: u32 = 0;
const BODY: u32 = 1;
const LID: u32 = 2;
const SEDAN: u32 = 3;

const COLOUR: AttributeId = 0;
const ORDER: AttributeId = 1;
const HOME: AttributeId = 2;
const TIMES: AttributeId = 3;

// The texts.
const RED: f64 = 1.0;
const BLUE: f64 = 2.0;

type Script = dyn Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync;

#[derive(Clone)]
struct Code(Arc<Script>);

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        (self.0)(call, run)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

/// A Source of sedans every 10 s and one of lids, each to a Station of 1 s of its own and one Drain:
/// `weld` and `press`. A sedan is red, a lid blue; both number their orders from 1, and their home
/// is `weld`.
struct Shop {
    model: ModelDescription,
    classes: Arc<ClassTree>,
    weld: u32,
    press: u32,
}

fn shop() -> Shop {
    let mut model = ModelDescription::new();
    let sedans = model.add_source(secs(10));
    let lids = model.add_source(secs(10));
    let weld = model.add_station(secs(1), never());
    let press = model.add_station(secs(1), never());
    let drain = model.add_drain();
    for (source, station, colour) in [(sedans, weld, RED), (lids, press, BLUE)] {
        let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
        model.set_mu_kind(source, kind);
        model.declare_attribute(kind, COLOUR, colour);
        model.declare_attribute(kind, ORDER, 0.0);
        model.declare_attribute(kind, HOME, f64::from(weld));
        model.set_source_values(source, vec![(ORDER, SourceValue::Sequence)]);
        model.connect(source, station);
        model.connect(station, drain);
    }
    model.set_texts(["", "red", "blue"].map(String::from).to_vec());
    let classes = Arc::new(ClassTree {
        names: ["MU", "Body", "Lid", "Sedan"].map(String::from).to_vec(),
        parents: vec![None, Some(MU), Some(MU), Some(BODY)],
        mu_kinds: vec![MU, SEDAN, LID],
        objects: Vec::new(),
    });
    model.set_classes(classes.clone());
    Shop { model, classes, weld, press }
}

impl Shop {
    fn table(&self, columns: Vec<Column>, row_index: Option<u32>, cells: &[f64]) -> Contents {
        Contents::new(Shape::new(columns, row_index, self.classes.clone()).unwrap(), cells).unwrap()
    }

    /// Times by class, down, and Station, across: bodies 20 s welded, lids 3 s pressed.
    fn cycle_times(&self) -> Contents {
        self.table(
            vec![Column::named("Class", Type::Class(None)), Column::of_object(self.weld, "weld", Type::Time), Column::of_object(self.press, "press", Type::Time)],
            Some(0),
            &[f64::from(BODY), ms(20), EMPTY, f64::from(LID), EMPTY, ms(3)],
        )
    }

    /// Each Station takes its time from this column and row of the table.
    fn time_from(&mut self, station: u32, table: TableId, column: ColumnAt, row: RowAt) {
        let lookup = self.model.add_lookup(Lookup { table: TableAt::Table(table), column, row });
        self.model.set_time_rules(station, TimeRules { lines: vec![TimeLine { when: Vec::new(), then: Some(LineTime::Cell(lookup)) }] });
    }

    fn with_code(&mut self, moments: &[Lifecycle], on_entry: Option<u32>, script: impl Fn(&HookCall, &mut HookRun<'_>) -> Result<Option<Decision>, HookError> + Send + Sync + 'static) {
        self.model.set_hooks(Box::new(Code(Arc::new(script))));
        for &moment in moments {
            self.model.set_lifecycle_hook(moment, Some(0));
        }
        if let Some(object) = on_entry {
            self.model.set_object_hooks(object, ObjectHooks { on_entry: Some(Hook::new(1)), ..ObjectHooks::default() });
        }
    }

    fn run(&self) -> SimulationRun {
        let mut run = self.model.build(0);
        run.set_recording(Recording::ALL);
        run
    }
}

/// Orders by number, with their pieces: 1 to 3.
fn orders(shop: &Shop) -> Contents {
    shop.table(vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Int)], Some(0), &[1.0, 10.0, 2.0, 20.0, 3.0, 30.0])
}

/// How long `station` worked on each MU that came in by `until`.
fn worked(run: &mut SimulationRun, station: u32, until: u64) -> Vec<u64> {
    run.advance_to(secs(until))
        .unwrap()
        .into_iter()
        .filter_map(|occurrence| match occurrence.kind {
            OccurrenceKind::WorkStarted { at, duration, .. } if at == station => Some(duration.as_secs()),
            _ => None,
        })
        .collect()
}

fn cells(run: &SimulationRun, table: TableId, column: u32) -> Vec<f64> {
    run.tables().unwrap().get(table).unwrap().column(column).to_vec()
}

#[test]
fn a_process_time_is_read_by_the_station_and_the_mus_class_or_one_above_it() {
    let mut shop = shop();
    let (object, table) = shop.model.add_table(TableDescription::new("Cycle times", shop.cycle_times()));
    for (at, station) in [(1, shop.weld), (2, shop.press)] {
        shop.time_from(station, table, ColumnAt::Place(at), RowAt::MuClass);
    }
    let mut run = shop.run();
    run.init().unwrap();
    let mut other = run.clone();
    assert_eq!(worked(&mut run, shop.weld, 45), [20, 20], "a sedan finds the row of bodies");
    assert_eq!(worked(&mut other, shop.press, 45), [3, 3, 3, 3]);
    let state = run.state();
    assert_eq!((state.objects[object as usize].kind, state.objects[object as usize].statistics.mus_in), (ObjectKind::Table, 0));
    assert_eq!((state.tables[0].object, state.tables[0].to_save.is_none(), state.tables[0].rows.rows()), (Some(object), true, 2));
}

#[test]
fn a_cell_is_found_by_every_kind_of_entry_and_heading() {
    let entries = |shop: &Shop| -> Vec<(&str, Contents, ColumnAt, RowAt)> {
        let time = || Column::named("Time", Type::Time);
        let by = |ty: Type, rows: &[f64]| shop.table(vec![Column::named("Entry", ty), time()], Some(0), rows);
        let weld = f64::from(shop.weld);
        let one = ColumnAt::Place(1);
        let headed = |heading: Column| shop.table(vec![Column::named("Entry", Type::Int), heading], None, &[1.0, ms(7)]);
        vec![
            ("a number of the row", by(Type::Int, &[5.0, ms(4), 6.0, ms(7)]), one, RowAt::Place(1)),
            ("an object known before the run", by(Type::Object(None), &[0.0, ms(4), weld, ms(7)]), one, RowAt::Entry(weld)),
            ("an object an attribute holds", by(Type::Object(None), &[0.0, ms(4), weld, ms(7)]), one, RowAt::Of(Value::Mu(HOME))),
            ("a text", by(Type::String, &[BLUE, ms(4), RED, ms(7)]), one, RowAt::Of(Value::Mu(COLOUR))),
            ("an MU's number", by(Type::Int, &[2.0, ms(4), 1.0, ms(7)]), one, RowAt::Of(Value::Mu(ORDER))),
            ("numbers far apart", by(Type::Int, &[1e9, ms(4), 1.0, ms(7)]), one, RowAt::Of(Value::Mu(ORDER))),
            ("an object's own attribute", by(Type::Int, &[2.0, ms(4), 9.0, ms(7)]), one, RowAt::Of(Value::Object { object: shop.weld, attribute: TIMES })),
            ("the class itself", by(Type::Class(None), &[f64::from(BODY), ms(4), f64::from(SEDAN), ms(7)]), one, RowAt::MuClass),
            ("a column by its class", headed(Column::of_class(BODY, "Body", Type::Time)), ColumnAt::MuClass, RowAt::Place(0)),
            ("a column by a text", headed(Column::named("red", Type::Time)), ColumnAt::Of(Value::Mu(COLOUR), HeadedBy::Name), RowAt::Place(0)),
            ("a column by an object", headed(Column::of_object(shop.weld, "weld", Type::Time)), ColumnAt::Of(Value::Mu(HOME), HeadedBy::Object), RowAt::Place(0)),
        ]
    };
    for at in 0..entries(&shop()).len() {
        let mut shop = shop();
        shop.model.set_object_attributes(shop.weld, vec![(TIMES, 9.0)]);
        let (what, contents, column, row) = entries(&shop).swap_remove(at);
        let (_, table) = shop.model.add_table(TableDescription::new("Times", contents));
        shop.time_from(shop.weld, table, column, row);
        let mut run = shop.run();
        run.init().unwrap();
        assert_eq!(worked(&mut run, shop.weld, 12), [7], "{what}");
    }
}

#[test]
fn a_table_in_an_attribute_or_a_cell_is_read_through_it() {
    let mut shop = shop();
    let steps = |time| shop.table(vec![Column::named("Step", Type::Int), Column::named("Time", Type::Time)], None, &[1.0, ms(time)]);
    let (body, lid) = (steps(8), steps(2));
    let body = shop.model.add_inner_table(TableDescription::new("Steps of Body", body));
    let lid = shop.model.add_inner_table(TableDescription::new("Steps of Lid", lid));
    let plans = shop.table(vec![Column::named("Class", Type::Class(None)), Column::named("Steps", Type::Table)], Some(0), &[f64::from(LID), f64::from(lid), f64::from(BODY), f64::from(body)]);
    let (object, plans) = shop.model.add_table(TableDescription::new("Plans", plans));
    shop.model.set_object_attributes(shop.weld, vec![(TIMES, f64::from(plans))]);
    let steps = shop.model.add_lookup(Lookup { table: TableAt::Table(plans), column: ColumnAt::Place(1), row: RowAt::MuClass });
    let time = shop.model.add_lookup(Lookup { table: TableAt::Cell(steps), column: ColumnAt::Place(1), row: RowAt::Place(0) });
    shop.model.set_time_rules(shop.weld, TimeRules { lines: vec![TimeLine { when: Vec::new(), then: Some(LineTime::Cell(time)) }] });
    let mut run = shop.run();
    run.init().unwrap();
    assert_eq!(worked(&mut run, shop.weld, 12), [8]);
    assert_eq!((run.tables().unwrap().of_object(object), run.object_value(shop.weld, TIMES)), (Some(plans), Some(f64::from(plans))));
}

#[test]
fn a_table_may_be_added_first_and_given_its_columns_and_rows_later() {
    let mut shop = shop();
    let (_, table) = shop.model.add_table(TableDescription::new("Plans", shop.table(Vec::new(), None, &[])));
    let steps = shop.table(vec![Column::named("Time", Type::Time)], None, &[ms(5)]);
    let steps = shop.model.add_inner_table(TableDescription::new("Steps", steps));
    let plans = shop.table(vec![Column::named("Steps", Type::Table), Column::named("Time", Type::Time)], None, &[f64::from(steps), ms(7)]);
    shop.model.set_table(table, TableDescription::new("Plans", plans));
    shop.time_from(shop.weld, table, ColumnAt::Place(1), RowAt::Place(0));
    let mut run = shop.run();
    run.init().unwrap();
    assert_eq!(worked(&mut run, shop.weld, 25), [7, 7]);
}

#[test]
#[should_panic(expected = "table \"Plans\" lies within itself")]
fn a_table_given_its_rows_later_isnt_in_one_of_them() {
    let mut shop = shop();
    let (_, table) = shop.model.add_table(TableDescription::new("Plans", shop.table(Vec::new(), None, &[])));
    let holder = shop.table(vec![Column::named("Plan", Type::Table)], None, &[f64::from(table)]);
    let holder = shop.model.add_inner_table(TableDescription::new("Holder", holder));
    let plans = shop.table(vec![Column::named("Plan", Type::Table)], None, &[f64::from(holder)]);
    shop.model.set_table(table, TableDescription::new("Plans", plans));
}

#[test]
#[should_panic(expected = "table \"Lists\" lies within itself")]
fn a_table_isnt_in_a_list_of_its_own_either() {
    let mut shop = shop();
    let (_, table) = shop.model.add_table(TableDescription::new("Lists", shop.table(Vec::new(), None, &[])));
    let lists = shop.table(vec![Column::named("List", Type::List(Box::new(Type::Int)))], None, &[f64::from(table)]);
    shop.model.set_table(table, TableDescription::new("Lists", lists));
}

#[test]
fn a_cell_changed_by_hand_takes_a_table_added_later_but_none_it_lies_in() {
    let mut shop = shop();
    let column = || vec![Column::named("Rows", Type::Table)];
    let (_, outer) = shop.model.add_table(TableDescription::new("Outer", shop.table(Vec::new(), None, &[])));
    let innermost = shop.model.add_inner_table(TableDescription::new("Innermost", shop.table(column(), None, &[f64::NAN])));
    let inner = shop.model.add_inner_table(TableDescription::new("Inner", shop.table(column(), None, &[f64::from(innermost)])));
    shop.model.set_table(outer, TableDescription::new("Outer", shop.table(column(), None, &[f64::from(inner)])));
    let mut run = shop.run();
    run.init().unwrap();
    let to = |table: u32| SetTo::Number(f64::from(table));
    run.edit_table(outer, &TableEdit::Rows(Arc::new(vec![to(inner), to(innermost)]))).unwrap();
    run.edit_table(outer, &TableEdit::SetCell { column: 0, row: 0, to: to(inner) }).unwrap();
    for (table, into) in [(innermost, outer), (innermost, inner), (inner, inner)] {
        let refused = run.edit_table(table, &TableEdit::SetCell { column: 0, row: 0, to: to(into) }).unwrap_err().to_string();
        assert!(refused.contains("lie within itself"), "{refused}");
    }
    for nothing in [99.0, 0.5, -1.0] {
        let refused = run.edit_table(outer, &TableEdit::SetCell { column: 0, row: 0, to: SetTo::Number(nothing) }).unwrap_err().to_string();
        assert!(refused.contains("which the model doesn't have"), "{refused}");
    }
}

#[test]
fn a_rule_compares_a_cell_and_the_record_says_which() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    let pieces = shop.model.add_lookup(Lookup { table: TableAt::Table(table), column: ColumnAt::Place(1), row: RowAt::Of(Value::Mu(ORDER)) });
    let many = Condition::Values { left: Operand::Cell(pieces), compare: Compare::AtLeast, right: Operand::Number(20.0) };
    let other = shop.model.add_drain();
    shop.model.connect(shop.weld, other);
    let to = |when, exit| RuleLine { when, then: Action::To(exit) };
    shop.model.set_rules(shop.weld, Rules { lines: vec![to(vec![vec![many]], 1), to(Vec::new(), 0)] });
    let mut run = shop.model.build(0);
    run.set_recording(Recording::only(&[OccurrenceType::Decided]));
    run.init().unwrap();
    run.advance_to(secs(35)).unwrap();
    assert_eq!(run.state().objects[other as usize].statistics.mus_in, 2, "orders 2 and 3");
    let read: Vec<_> = run.take_decisions().into_iter().filter(|decision| decision.object == shop.weld).map(|decision| (decision.line, decision.read[0].what.clone())).collect();
    let cell = |row: u32, value| Readout::Cell { table, column: 1, row, value };
    assert_eq!(read, [(Some(1), cell(0, 10.0)), (Some(0), cell(1, 20.0)), (Some(0), cell(2, 30.0))]);
}

fn missing(run: &mut SimulationRun) -> crabsim::tables::MissingCell {
    match run.advance_to(secs(1_000)).unwrap_err().error {
        RunError::MissingCell(missing) => *missing,
        other => panic!("{other}"),
    }
}

#[test]
fn a_cell_without_a_value_ends_the_run_naming_table_column_and_row() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (object, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    let pieces = shop.model.add_lookup(Lookup { table: TableAt::Table(table), column: ColumnAt::Place(1), row: RowAt::Of(Value::Mu(ORDER)) });
    let some = Condition::Values { left: Operand::Cell(pieces), compare: Compare::Above, right: Operand::Number(0.0) };
    shop.model.set_rules(shop.weld, Rules { lines: vec![RuleLine { when: vec![vec![some]], then: Action::To(0) }] });
    for recording in [Recording::ALL, Recording::only(&[OccurrenceType::Decided])] {
        let mut run = shop.model.build(0);
        run.set_recording(recording);
        run.init().unwrap();
        let missing = missing(&mut run);
        assert_eq!((missing.table.as_str(), missing.object, missing.time), ("Orders", Some(object), secs(41)), "order 4 leaves the weld at 41 s");
        assert_eq!((&missing.column, &missing.row, missing.has_column, missing.has_row), (&Sought::Name("Pieces".into()), &Sought::Value(4.0), true, false));
        assert_eq!(run.time(), secs(41));
    }

    // A process time, by class: no row, then an empty cell.
    for (row, has_row) in [(LID, false), (BODY, true)] {
        let mut shop = self::shop();
        let contents = shop.table(vec![Column::named("Class", Type::Class(None)), Column::of_object(shop.weld, "weld", Type::Time)], Some(0), &[f64::from(row), EMPTY]);
        let (_, table) = shop.model.add_table(TableDescription::new("Cycle times", contents));
        shop.time_from(shop.weld, table, ColumnAt::Place(1), RowAt::MuClass);
        let mut run = shop.run();
        run.init().unwrap();
        let missing = missing(&mut run);
        assert_eq!((&missing.row, missing.has_row, missing.time), (&Sought::Class("Sedan".into()), has_row, secs(10)));
        let says = format!("at 00:00:10 table \"Cycle times\" had no value for MU {} in column \"weld\", row \"Sedan\": {}", missing.mu, if has_row { "the cell is empty" } else { "it has no such row" });
        assert_eq!(missing.to_string(), says);
    }
}

/// Code that at each sedan welded appends its order, with its number for pieces, and deletes the
/// first row once there are more than four.
fn queue(shop: &mut Shop, table: TableId) {
    shop.with_code(&[], Some(shop.weld), move |call, run| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            let order = 100.0 + run.mu_value(mu.id, ORDER).unwrap();
            // Refused in a run that begins with the rows of one before it.
            let _ = run.append_row(table, &[order, f64::from(mu.id)]);
            if run.table(table).unwrap().rows() > 4 {
                run.delete_row(table, 0).unwrap();
            }
        }
        Ok(None)
    });
}

#[test]
fn code_changes_rows_and_reset_puts_them_back_unless_they_are_to_stay() {
    for reset_to_default in [true, false] {
        let mut shop = shop();
        let contents = orders(&shop);
        let (_, table) = shop.model.add_table(TableDescription { reset_to_default, ..TableDescription::new("Orders", contents.clone()) });
        queue(&mut shop, table);
        let mut run = shop.run();
        run.init().unwrap();
        run.advance_to(secs(35)).unwrap();
        assert_eq!(cells(&run, table, 0), [3.0, 101.0, 102.0, 103.0]);
        let rows = run.tables().unwrap().get(table).unwrap();
        assert_eq!((rows.row_of(102.0), rows.row_of(1.0)), (Some(2), None), "the index follows");
        assert_eq!(run.state().tables[0].to_save.is_some(), !reset_to_default);
        run.reset();
        let kept: &[f64] = if reset_to_default { &[1.0, 2.0, 3.0] } else { &[3.0, 101.0, 102.0, 103.0] };
        assert_eq!(cells(&run, table, 0), kept);
        assert_eq!(run.state().tables[0].to_save.as_ref().map(|rows| rows.column(0).to_vec()), (!reset_to_default).then(|| kept.to_vec()));
        // Another run of the model, as each of an experiment's is, begins with the model's rows, and
        // the model keeps its own.
        assert_eq!(cells(&shop.run(), table, 0), [1.0, 2.0, 3.0]);
        assert_eq!(*shop.model.tables()[table as usize].rows, contents);
        run.init().unwrap();
        run.advance_to(secs(35)).unwrap();
        assert_eq!(cells(&run, table, 0), [3.0, 101.0, 102.0, 103.0]);
    }
}

#[test]
fn what_doesnt_fit_a_table_is_refused_with_why_and_changes_nothing() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    let columns = vec![
        Column::named("On", Type::Bool), Column::named("Time", Type::Time), Column::named("Text", Type::String), Column { words: vec![RED], ..Column::named("Colour", Type::Enum("Colour".into())) },
        Column::named("At", Type::Object(None)), Column::named("Body", Type::Class(Some("Body".into()))), Column::named("Rows", Type::Table),
    ];
    let typed = shop.table(columns, None, &[1.0, ms(1), RED, RED, 0.0, f64::from(SEDAN), f64::from(table)]);
    let (_, typed) = shop.model.add_table(TableDescription::new("Typed", typed));
    shop.with_code(&[Lifecycle::BeforeInit, Lifecycle::BeforeReset], None, move |call, run| {
        let refused = |done: Result<(), TableError>| done.unwrap_err().reason;
        if matches!(call.kind, CallKind::Lifecycle(Lifecycle::BeforeReset)) {
            assert!(refused(run.set_cell(table, 1, 0, 1.0)).contains("may only read"));
            return Ok(None);
        }
        assert_eq!(refused(run.set_cell(table, 0, 0, 3.0)), "table \"Orders\": row #3 has 3 in its row index already, and two rows can't have the same");
        assert!(refused(run.append_row(table, &[2.0, 1.0])).contains("row #2 has 2"));
        assert_eq!(refused(run.append_row(table, &[7.0])), "table \"Orders\" has 2 columns, and the row has 1 values");
        assert_eq!(refused(run.set_cell(table, 1, 0, 1.5)), "table \"Orders\": 1.5 is no Int, which column \"Pieces\" holds");
        assert_eq!(refused(run.set_cell(table, 2, 0, 1.0)), "table \"Orders\" has 2 columns, no column #3");
        assert_eq!(refused(run.delete_row(table, 3)), "table \"Orders\" has 3 rows, no row #4");
        assert_eq!(refused(run.set_cell(9, 0, 0, 1.0)), "the model has no table 9");
        assert!(refused(run.set_cell(table, 1, 0, f64::INFINITY)).contains("no Int"));
        for (column, wrong) in [(0, 2.0), (1, -1.0), (1, 0.5), (2, 3.0), (3, BLUE), (4, 99.0), (4, 0.5), (5, f64::from(LID)), (5, 9.0)] {
            assert!(refused(run.set_cell(typed, column, 0, wrong)).contains("is no"), "{column} {wrong}");
        }
        assert_eq!(refused(run.set_cell(typed, 6, 0, 0.0)), "table \"Typed\": column \"Rows\" holds Tables, which code can't set");
        // Its own entry again, and an empty one, are fine.
        run.set_cell(table, 0, 0, 1.0).unwrap();
        run.set_cell(table, 1, 0, EMPTY).unwrap();
        assert_eq!(run.cell(table, 1, 0), None);
        Ok(None)
    });
    let mut run = shop.run();
    run.init().unwrap();
    assert_eq!(cells(&run, table, 0), [1.0, 2.0, 3.0]);
    run.reset();
    run.init().unwrap();
}

#[test]
fn a_row_too_many_ends_the_run_naming_the_table() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (object, table) = shop.model.add_table(TableDescription { row_limit: 5, ..TableDescription::new("Orders", contents) });
    shop.with_code(&[], Some(shop.weld), move |call, run| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            let _ = run.append_row(table, &[100.0 + f64::from(mu.id), 1.0]);
        }
        Ok(None)
    });
    let mut run = shop.run();
    run.init().unwrap();
    let RunError::TableFull(full) = run.advance_to(secs(1_000)).unwrap_err().error else { panic!("it goes on") };
    assert_eq!((full.object, full.limit, full.time), (Some(object), 5, secs(30)));
    assert_eq!(full.to_string(), "at 00:00:30 code appended a row to table \"Orders\", which has 5 already, its row limit");
    assert_eq!(cells(&run, table, 0).len(), 5);
    run.reset();
    run.init().unwrap();
    assert!(run.advance_to(secs(25)).is_ok());
}

#[test]
fn rows_added_together_that_dont_all_fit_change_nothing() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    let other = shop.table(vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Float)], None, &[7.0, 1.0]);
    let (_, other) = shop.model.add_table(TableDescription::new("Weights", other));
    let new = shop.table(vec![Column::named("No", Type::Int), Column::named("Of them", Type::Int)], None, &[8.0, 1.0, 9.0, 2.0]);
    let (_, new) = shop.model.add_table(TableDescription::new("New", new));
    shop.with_code(&[Lifecycle::BeforeInit, Lifecycle::BeforeReset], None, move |call, run| {
        let refused = |done: Result<(), TableError>| done.map_err(|error| (error.kind, error.reason)).unwrap_err();
        if matches!(call.kind, CallKind::Lifecycle(Lifecycle::BeforeReset)) {
            let done = [run.insert_rows(table, None, 2, &[7.0, 1.0]), run.copy_rows(table, new), run.delete_rows(table, vec![0]), run.clear_table(table), run.sort_table(table, &[], &|_| None), run.take_row(table, true).map(|_| ())];
            for done in done {
                assert!(refused(done).1.contains("may only read"));
            }
            let order = Term::Test { column: ColumnBy::Name("Order"), comparison: Comparison::Is, against: Against::Number(ValueKind::Int, 9.0) };
            assert_eq!(run.find_row(table, 0, &[order]), Ok(Some(0)), "a search changes nothing");
            return Ok(None);
        }
        let before = run.table(table).unwrap().clone();
        let mut insert = |rows: &[f64], width| refused(run.insert_rows(table, Some(1), width, rows));
        assert_eq!(insert(&[7.0, 1.0, 8.0, 1.5], 2).0, TableErrorKind::WrongType);
        assert_eq!(insert(&[7.0, 1.0, 3.0, 1.0], 2).0, TableErrorKind::TakenEntry);
        assert_eq!(insert(&[7.0, 1.0, 8.0, 1.0, 7.0, 2.0], 2).0, TableErrorKind::TakenEntry, "twice among the new ones");
        assert_eq!(insert(&[7.0, 8.0, 9.0], 1).0, TableErrorKind::Other);
        assert_eq!(refused(run.insert_rows(table, Some(4), 2, &[7.0, 1.0])).0, TableErrorKind::NoRow);
        assert_eq!(refused(run.delete_rows(table, vec![0, 3])).0, TableErrorKind::NoRow);
        assert_eq!(refused(run.copy_rows(table, other)).0, TableErrorKind::WrongType);
        assert_eq!(refused(run.copy_rows(table, table)).0, TableErrorKind::TakenEntry);
        assert_eq!(refused(run.sort_table(table, &[SortBy { column: ColumnBy::Name("Due"), descending: false }], &|_| None)).0, TableErrorKind::NoColumn);
        assert_eq!(run.table(table).unwrap(), &before);
        // What fits goes in as a whole.
        run.insert_rows(table, Some(4 - 1), 2, &[]).unwrap();
        run.insert_rows(table, Some(1), 2, &[7.0, 70.0, 6.0, EMPTY]).unwrap();
        run.copy_rows(table, new).unwrap();
        run.copy_rows(new, new).unwrap();
        assert_eq!(run.table(new).unwrap().column(0), [8.0, 9.0, 8.0, 9.0]);
        assert_eq!(run.table(table).unwrap().column(0), [1.0, 7.0, 6.0, 2.0, 3.0, 8.0, 9.0]);
        run.delete_rows(table, vec![5, 0, 5]).unwrap();
        run.sort_table(table, &[SortBy { column: ColumnBy::Name("Order"), descending: true }], &|_| None).unwrap();
        assert_eq!([0, 1, 2, 3, 4].map(|row| run.cell(table, 1, row)), [Some(2.0), Some(70.0), None, Some(30.0), Some(20.0)]);
        let rows = run.table(table).unwrap();
        assert_eq!([9.0, 7.0, 6.0, 3.0, 2.0, 1.0].map(|order| rows.row_of(order)), [Some(0), Some(1), Some(2), Some(3), Some(4), None]);
        assert_eq!(run.column_figure(table, ColumnBy::Name("Pieces"), ColumnFigure::Sum), Ok(Some(122.0)));
        run.delete_rows(table, vec![2, 3, 4]).unwrap();
        Ok(None)
    });
    let mut run = shop.run();
    run.init().unwrap();
    assert_eq!(cells(&run, table, 0), [9.0, 7.0]);
    run.reset();
    assert_eq!(cells(&run, table, 0), [1.0, 2.0, 3.0]);
}

#[test]
fn rows_too_many_at_once_end_the_run_and_none_is_added() {
    for copied in [false, true] {
        let mut shop = shop();
        let contents = orders(&shop);
        let (object, table) = shop.model.add_table(TableDescription { row_limit: 5, ..TableDescription::new("Orders", contents) });
        let new = shop.table(vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Int)], None, &[7.0, 1.0, 8.0, 1.0, 9.0, 1.0]);
        let (_, new) = shop.model.add_table(TableDescription::new("New", new));
        shop.with_code(&[], Some(shop.weld), move |_, run| {
            let _ = if copied { run.copy_rows(table, new) } else { run.insert_rows(table, Some(0), 2, &[7.0, 1.0, 8.0, 1.0, 9.0, 1.0]) };
            Ok(None)
        });
        let mut run = shop.run();
        run.init().unwrap();
        let RunError::TableFull(full) = run.advance_to(secs(1_000)).unwrap_err().error else { panic!("it goes on") };
        assert_eq!((full.object, full.limit), (Some(object), 5));
        assert_eq!(full.to_string(), "at 00:00:10 code added more rows to table \"Orders\" than fit: it has 3, and its row limit is 5");
        assert_eq!(cells(&run, table, 0), [1.0, 2.0, 3.0]);
    }
}

#[test]
fn code_puts_a_table_back_during_a_run_and_after_reset() {
    for (reset_to_default, moment) in [(true, None), (false, None), (true, Some(Lifecycle::AfterReset)), (false, Some(Lifecycle::AfterReset)), (false, Some(Lifecycle::BeforeInit))] {
        let mut shop = shop();
        let (own, class) = (orders(&shop), Arc::new(Contents::new(orders(&shop).shape().clone(), &[8.0, 80.0]).unwrap()));
        let (_, table) = shop.model.add_table(TableDescription { reset_to_default, class_rows: Some(class), ..TableDescription::new("Orders", own) });
        shop.with_code(moment.as_slice(), Some(shop.weld), move |call, run| {
            match &call.kind {
                CallKind::Entry { mu, .. } if moment.is_none() && run.time() == secs(20) => run.restore_table(table).and_then(|()| run.append_row(table, &[f64::from(mu.id) + 100.0, 0.0])).unwrap(),
                CallKind::Entry { .. } => run.set_cell(table, 1, 0, 0.0).unwrap(),
                _ => run.restore_table(table).unwrap(),
            }
            Ok(None)
        });
        let mut run = shop.run();
        run.init().unwrap();
        run.advance_to(secs(25)).unwrap();
        if moment.is_none() {
            assert_eq!(cells(&run, table, 0)[..1], [8.0]);
            assert_eq!(cells(&run, table, 0).len(), 2);
        }
        run.reset();
        run.init().unwrap();
        let expected: usize = match (moment, reset_to_default) {
            (None, false) => 2,
            (None, true) => 3,
            _ => 1,
        };
        assert_eq!(cells(&run, table, 0).len(), expected, "{moment:?} {reset_to_default}");
    }
}

#[test]
fn putting_a_table_back_puts_back_the_tables_in_its_cells() {
    let mut shop = shop();
    let inner = shop.table(vec![Column::named("Time", Type::Time)], None, &[ms(1)]);
    let inner_rows = Arc::new(inner.clone());
    let inner = shop.model.add_inner_table(TableDescription { class_rows: Some(inner_rows), reset_to_default: false, ..TableDescription::new("Inner", inner) });
    let outer = shop.table(vec![Column::named("Rows", Type::Table)], None, &[f64::from(inner)]);
    let class_rows = Some(Arc::new(outer.clone()));
    let (_, outer) = shop.model.add_table(TableDescription { class_rows, ..TableDescription::new("Outer", outer) });
    shop.with_code(&[Lifecycle::BeforeInit], Some(shop.weld), move |call, run| {
        match call.kind {
            CallKind::Lifecycle(_) => run.set_cell(inner, 0, 0, ms(5)).unwrap(),
            _ => run.restore_table(outer).unwrap(),
        }
        Ok(None)
    });
    let mut run = shop.run();
    run.init().unwrap();
    assert_eq!(cells(&run, inner, 0), [ms(5)]);
    run.advance_to(secs(12)).unwrap();
    assert_eq!(cells(&run, inner, 0), [ms(1)]);
}

#[test]
fn a_change_by_hand_stays_over_reset_and_one_by_code_beside_it_goes() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    queue(&mut shop, table);
    let mut run = shop.run();
    run.init().unwrap();
    run.advance_to(secs(25)).unwrap();
    assert_eq!(cells(&run, table, 0), [2.0, 3.0, 101.0, 102.0], "code deleted the first row");
    let set = |column, row, to: f64| TableEdit::SetCell { column, row, to: SetTo::Number(to) };
    run.edit_table(table, &set(1, 1, 33.0)).unwrap();
    run.edit_table(table, &set(1, 2, 7.0)).unwrap();
    run.edit_table(table, &TableEdit::Delete(0)).unwrap();
    run.edit_table(table, &TableEdit::Append(vec![SetTo::Number(9.0), SetTo::Number(90.0)])).unwrap();
    assert_eq!(cells(&run, table, 0), [3.0, 101.0, 102.0, 9.0]);
    assert!(run.edit_table(table, &set(0, 0, 9.0)).unwrap_err().to_string().contains("row #4 has 9"));
    assert!(run.edit_table(table, &TableEdit::Rows(Arc::new(vec![SetTo::Number(1.0); 4]))).unwrap_err().to_string().contains("rows #1 and #2 have the same entry"));
    assert!(run.state().tables[0].to_save.is_none(), "whoever changes it by hand has the change");
    run.reset();
    assert_eq!((cells(&run, table, 0), cells(&run, table, 1)), (vec![1.0, 3.0, 9.0], vec![10.0, 33.0, 90.0]));
    run.edit_table(table, &TableEdit::Rows(Arc::new([5.0, 50.0, 6.0, 60.0].map(SetTo::Number).to_vec()))).unwrap();
    run.edit_table(table, &TableEdit::RowLimit(2)).unwrap();
    assert!(run.edit_table(table, &TableEdit::Append(vec![SetTo::Number(9.0), SetTo::Number(90.0)])).is_err());
    run.edit_table(table, &TableEdit::ResetToDefault(false)).unwrap();
    run.reset();
    assert_eq!(cells(&run, table, 0), [5.0, 6.0]);
    run.edit_table(table, &TableEdit::Restore).unwrap();
    assert_eq!(cells(&run, table, 0), [0.0; 0], "its class has no rows");
}

#[test]
fn texts_code_and_users_add_stay_with_the_rows_that_hold_them() {
    let mut shop = shop();
    let contents = shop.table(vec![Column::named("Name", Type::String)], Some(0), &[RED]);
    let (_, table) = shop.model.add_table(TableDescription { reset_to_default: false, ..TableDescription::new("Names", contents) });
    shop.with_code(&[], Some(shop.weld), move |_, run| {
        if run.time() == secs(10) {
            let text = run.text_value("made up").unwrap();
            run.append_row(table, &[text]).unwrap();
        }
        Ok(None)
    });
    let mut run = shop.run();
    run.edit_table(table, &TableEdit::Append(vec![SetTo::from("by hand")])).unwrap();
    run.init().unwrap();
    run.advance_to(secs(12)).unwrap();
    run.reset();
    assert_eq!(cells(&run, table, 0), [RED, 3.0, 4.0]);
    assert_eq!(run.state().added_texts, ["by hand", "made up"]);
}

#[test]
fn a_checkpoint_shares_a_tables_rows_until_code_changes_them_and_goes_on_from_its_own() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, changed) = shop.model.add_table(TableDescription::new("Orders", contents.clone()));
    let (_, read) = shop.model.add_table(TableDescription::new("Fixed", contents));
    queue(&mut shop, changed);
    let mut run = shop.run();
    run.init().unwrap();
    run.advance_to(secs(25)).unwrap();
    let mut checkpoint = run.clone();
    let shares = |a: &SimulationRun, b: &SimulationRun, table: TableId| Arc::ptr_eq(&a.state().tables[table as usize].rows, &b.state().tables[table as usize].rows);
    assert!(shares(&run, &checkpoint, changed) && shares(&run, &shop.run(), read));
    run.advance_to(secs(45)).unwrap();
    assert!(!shares(&run, &checkpoint, changed) && shares(&run, &checkpoint, read));
    assert_eq!(cells(&checkpoint, changed, 0), [2.0, 3.0, 101.0, 102.0]);
    checkpoint.advance_to(secs(45)).unwrap();
    assert_eq!(cells(&checkpoint, changed, 0), cells(&run, changed, 0));
}

/// A clock that goes on by an hour at each reading, so a session gets where it is told to go.
struct Hurrying(std::sync::atomic::AtomicU64);

impl crabsim::Clock for Hurrying {
    fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.0.fetch_add(3_600, std::sync::atomic::Ordering::Relaxed))
    }
}

fn session(model: &ModelDescription, settings: SessionSettings) -> LiveSession {
    let model = model.clone();
    LiveSession::with_settings(move || model.build(0), Hurrying(Default::default()), settings)
}

/// The last state a session reports once it has done everything asked, and the errors on the way.
fn settled(session: &LiveSession) -> (RunState, Vec<SessionError>) {
    session.sync().unwrap();
    session.request_state().unwrap();
    let (mut state, mut errors) = (None, Vec::new());
    session.sync().unwrap();
    for output in session.outputs().try_iter() {
        match output {
            SessionOutput::State(new) => state = Some(new),
            SessionOutput::Error(error) => errors.push(error),
            _ => {}
        }
    }
    (state.expect("asked for"), errors)
}

fn first_column(state: &RunState) -> Vec<f64> {
    state.tables[0].rows.column(0).to_vec()
}

#[test]
fn a_live_session_goes_back_over_codes_changes_and_keeps_those_by_hand() {
    for reset_to_default in [true, false] {
        let mut shop = shop();
        let contents = orders(&shop);
        let (_, table) = shop.model.add_table(TableDescription { reset_to_default, ..TableDescription::new("Orders", contents) });
        queue(&mut shop, table);
        let session = session(&shop.model, SessionSettings { checkpoint_spacing: 5, ..SessionSettings::default() });
        session.go_to(secs(25)).unwrap();
        assert_eq!(first_column(&settled(&session).0), [2.0, 3.0, 101.0, 102.0]);
        session.edit_table(table, TableEdit::Append(vec![SetTo::Number(9.0), SetTo::Number(90.0)])).unwrap();
        session.edit_table(table, TableEdit::Append(vec![SetTo::Number(9.0), SetTo::Number(90.0)])).unwrap();
        let (state, errors) = settled(&session);
        assert_eq!(first_column(&state), [2.0, 3.0, 101.0, 102.0, 9.0]);
        assert!(matches!(&errors[..], [SessionError::Run(RunError::TableEdit(why))] if why.contains("two rows can't have the same")), "{errors:?}");
        // Back before the change by hand and all of code's.
        session.go_back(secs(5)).unwrap();
        assert_eq!(first_column(&settled(&session).0), [1.0, 2.0, 3.0, 9.0], "it is the model's now");
        session.go_to(secs(15)).unwrap();
        assert_eq!(first_column(&settled(&session).0), [2.0, 3.0, 9.0, 101.0]);
        // Once more over what was kept, whose run goes on as it did.
        session.go_back(secs(5)).unwrap();
        session.go_to(secs(15)).unwrap();
        assert_eq!(first_column(&settled(&session).0), [2.0, 3.0, 9.0, 101.0]);
        session.reset().unwrap();
        let kept: &[f64] = if reset_to_default { &[1.0, 2.0, 3.0, 9.0] } else { &[2.0, 3.0, 9.0, 101.0] };
        let state = settled(&session).0;
        assert_eq!(first_column(&state), kept, "as shown, not as computed ahead");
        assert_eq!(state.tables[0].to_save.is_some(), !reset_to_default);
    }
}

#[test]
fn reset_that_keeps_changes_keeps_what_code_wrote_as_shown() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (_, table) = shop.model.add_table(TableDescription::new("Orders", contents));
    queue(&mut shop, table);
    let session = session(&shop.model, SessionSettings { reset_keeps_changes: true, ..SessionSettings::default() });
    session.go_to(secs(45)).unwrap();
    session.sync().unwrap();
    // Reset right behind going back finds the run still on its way.
    session.go_back(secs(25)).unwrap();
    session.reset().unwrap();
    let state = settled(&session).0;
    assert_eq!(first_column(&state), [2.0, 3.0, 101.0, 102.0]);
    assert_eq!(state.tables[0].to_save.as_ref().map(|rows| rows.rows()), Some(4));
}

#[test]
fn nothing_connects_to_a_table_or_moves_into_it() {
    let mut shop = shop();
    let contents = orders(&shop);
    let (object, _) = shop.model.add_table(TableDescription::new("Orders", contents));
    let mut model = shop.model.clone();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| model.connect(shop.weld, object))).is_err());
    shop.with_code(&[], Some(shop.weld), move |call, run| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            assert!(run.move_mu(mu.id, object).is_err());
            assert_eq!(run.state(object).unwrap().kind, ObjectKind::Table);
        }
        Ok(None)
    });
    let mut run = shop.run();
    run.init().unwrap();
    run.schedule_event(secs(5), crabsim::EventType::PauseOn, object).unwrap();
    run.advance_to(secs(30)).unwrap();
}
