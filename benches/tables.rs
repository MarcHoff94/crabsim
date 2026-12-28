//! What reading a table by index costs (ADR 0044), by each kind of entry, on tables of 10, 1,000
//! and 100,000 rows, and what searching and changing one costs (ADR 0047): `cargo bench --bench
//! tables`, about a minute, or `-- searches` for the second alone.
//!
//! First the lookups alone, visiting rows all over the table, so the larger tables' figures hold
//! the memory's own slowness too. Then a run whose Stations take each MU's process time from the
//! table, against the same run with the time written in the line: every cell holds that time, so
//! both runs are the same, event for event, and the difference is the lookup. Last a run whose
//! Sources work off an order list of so many rows, against the same run with Sources of one MU kind.
//!
//! Searches look for what only the last row has, the most a search can cost, against a loop over
//! the cells. Changes are made as code makes them, in a hook.
//!
//! `cargo test --all-targets` runs this without `--bench`: then it only checks that they are the
//! same.

use crabsim::attributes::SourceValue;
use crabsim::flows::FailureProfile;
use crabsim::random_numbers::Distribution;
use crabsim::rules::{LineTime, TimeLine, TimeRules};
use crabsim::search::{Against, ColumnBy, ColumnFigure, Comparison, Search, SortBy, Term, ValueKind};
use crabsim::tables::{Column, ColumnAt, Contents, RowAt, Shape, TableAt, Value};
use crabsim::{ClassTree, Decision, HookCall, HookError, HookRun, Hooks, Lifecycle, Lookup, ModelDescription, MuKind, SimTime, SourceOrders, TableDescription, TableId, Type};
use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const SIZES: [u32; 3] = [10, 1_000, 100_000];
/// Lines of a Source and a Station in the run, each with its own MU class, entries and row.
const LINES: u32 = 10;
/// What every cell holds, and the line without a table: a second.
const WORK: SimTime = SimTime::from_secs(1);

const ENTRY: u16 = 0;

/// How a row is found.
#[derive(Clone, Copy, PartialEq)]
enum By {
    /// By its place, known before the run.
    Place,
    /// By the MU's class.
    MuClass,
    /// By the MU's class, which has no row of its own: the class above it has.
    ClassAbove,
    /// By an object, a text or a whole number in an attribute: all are read from an array.
    Attribute,
    /// By numbers far apart, which are hashed.
    Sparse,
}

const WAYS: [(By, &str); 5] = [
    (By::Place, "place"),
    (By::MuClass, "MU's class"),
    (By::ClassAbove, "class above it"),
    (By::Attribute, "object, text, number"),
    (By::Sparse, "numbers far apart"),
];

/// The row's entry: numbers far apart are 1,000,003 from one to the next.
fn entry(by: By, row: u32) -> f64 {
    match by {
        By::Sparse => f64::from(row) * 1_000_003.0,
        _ => f64::from(row),
    }
}

/// Classes for a table of `rows` rows: one for each row, then one derived from each of the first
/// `LINES`. The MUs' kinds are of the first ones, spread over the rows, or of those derived.
fn classes(by: By, rows: u32) -> Arc<ClassTree> {
    let derived = (0..LINES).map(|line| row_of_line(line, rows));
    let kinds = match by {
        By::ClassAbove => (rows..rows + LINES).collect::<Vec<u32>>(),
        _ => derived.clone().collect(),
    };
    Arc::new(ClassTree {
        names: (0..rows + LINES).map(|class| format!("class {class}")).collect(),
        parents: std::iter::repeat_n(None, rows as usize).chain(derived.map(Some)).collect(),
        // The first kind is the one a model always has.
        mu_kinds: std::iter::once(0).chain(kinds).collect(),
        objects: Vec::new(),
    })
}

fn row_of_line(line: u32, rows: u32) -> u32 {
    line * (rows / LINES)
}

fn table(by: By, rows: u32) -> Contents {
    let ty = match by {
        By::MuClass | By::ClassAbove => Type::Class(None),
        _ => Type::Int,
    };
    let shape = Shape::new(vec![Column::named("Entry", ty), Column::named("Time", Type::Time)], Some(0), classes(by, rows)).expect("the columns fit");
    let cells: Vec<f64> = (0..rows).flat_map(|row| [entry(by, row), WORK.as_millis() as f64]).collect();
    Contents::new(shape, &cells).expect("the rows fit")
}

/// Nanoseconds a lookup alone, visiting `count` rows all over the table.
fn alone(by: By, rows: u32, count: u32) -> f64 {
    let contents = table(by, rows);
    let kinds: Vec<u16> = (1..=LINES as u16).collect();
    // Worked out before, so only the lookups are timed.
    let entries: Vec<f64> = (0..count).map(|n| entry(by, (u64::from(n) * 7919 % u64::from(rows)) as u32)).collect();
    let start = Instant::now();
    let mut sum = 0.0;
    for (n, &entry) in entries.iter().enumerate() {
        let row = match by {
            By::Place => Some(entry as u32),
            By::MuClass | By::ClassAbove => contents.row_of_mu(kinds[n % kinds.len()]),
            _ => contents.row_of(entry),
        };
        sum += row.and_then(|row| contents.cell(1, row)).expect("each has a cell");
    }
    black_box(sum);
    start.elapsed().as_secs_f64() * 1e9 / f64::from(count)
}

/// `LINES` lines of a Source, a Station and a Drain, each Station's process time given by a line
/// that reads the table by `by`, or with none written in it.
fn model(from: Option<(By, u32)>) -> ModelDescription {
    let mut model = ModelDescription::new();
    let lookup = from.map(|(by, rows)| {
        model.set_classes(classes(by, rows));
        let (_, table) = model.add_table(TableDescription::new("Times", table(by, rows)));
        move |line: u32| Lookup {
            table: TableAt::Table(table),
            column: ColumnAt::Place(1),
            row: match by {
                By::Place => RowAt::Place(row_of_line(line, rows)),
                By::MuClass | By::ClassAbove => RowAt::MuClass,
                By::Attribute | By::Sparse => RowAt::Of(Value::Mu(ENTRY)),
            },
        }
    });
    for line in 0..LINES {
        let source = model.add_source(SimTime::from_secs(10));
        let station = model.add_station(SimTime::from_secs(5), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
        let drain = model.add_drain();
        model.connect(source, station);
        model.connect(station, drain);
        let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
        model.set_mu_kind(source, kind);
        model.declare_attribute(kind, ENTRY, 0.0);
        let value = from.map_or(0.0, |(by, rows)| entry(by, row_of_line(line, rows)));
        model.set_source_values(source, vec![(ENTRY, SourceValue::Value(value))]);
        let then = match &lookup {
            Some(lookup) => LineTime::Cell(model.add_lookup(lookup(line))),
            None => LineTime::Time(WORK),
        };
        model.set_time_rules(station, TimeRules { lines: vec![TimeLine { when: Vec::new(), then: Some(then) }] });
    }
    model
}

/// `LINES` Sources, each into a Station and a Drain, making MUs of one kind, or working off a list of
/// `rows` orders of an MU each, over and over: every order costs a step to the next row.
fn ordered(rows: Option<u32>) -> ModelDescription {
    let mut model = ModelDescription::new();
    let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    let table = rows.map(|rows| {
        let classes = Arc::new(ClassTree { names: vec!["MU".into(), "Body".into()], parents: vec![None, Some(0)], mu_kinds: vec![0, 1], objects: Vec::new() });
        model.set_classes(classes.clone());
        let columns = vec![Column::named("Product", Type::Class(None)), Column::named("Count", Type::Int), Column::named("Start", Type::Time)];
        let cells: Vec<f64> = (0..rows).flat_map(|_| [1.0, 1.0, 0.0]).collect();
        model.add_table(TableDescription::new("Orders", Contents::new(Shape::new(columns, None, classes).expect("the columns fit"), &cells).expect("the rows fit"))).1
    });
    for _ in 0..LINES {
        let source = model.add_source(SimTime::from_secs(10));
        let station = model.add_station(SimTime::from_secs(5), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
        let drain = model.add_drain();
        model.connect(source, station);
        model.connect(station, drain);
        model.set_mu_kind(source, kind);
        model.set_source_orders(source, table.map(|table| SourceOrders { table, product: 0, count: 1, start: Some(2), values: Vec::new(), repeat: true }));
    }
    model
}

/// The MUs worked on, the events and the seconds it took.
fn measure(model: &ModelDescription, length: SimTime) -> (u64, u64, f64) {
    let mut run = model.build(0);
    run.init().unwrap();
    let start = Instant::now();
    run.advance_to(length).unwrap();
    let wall = start.elapsed().as_secs_f64();
    let state = run.state();
    let mus = state.objects.iter().filter(|object| object.kind == crabsim::ObjectKind::Drain).map(|drain| drain.statistics.mus_in).sum();
    (mus, run.events_processed(), wall)
}

/// A table to search: an entry of the row index, and a value of which every row has its own, in no
/// order but for the last, the highest.
fn searched(rows: u32) -> Contents {
    let shape = Shape::new(vec![Column::named("Entry", Type::Int), Column::named("Value", Type::Float), Column::named("Place", Type::Int)], Some(0), classes(By::Sparse, LINES)).expect("the columns fit");
    let value = |row: u32| if row + 1 == rows { rows } else { (u64::from(row) * 7919 % u64::from(rows - 1)) as u32 };
    let cells: Vec<f64> = (0..rows).flat_map(|row| [entry(By::Sparse, row), f64::from(value(row)), f64::from(row)]).collect();
    Contents::new(shape, &cells).expect("the rows fit")
}

fn test(column: u32, comparison: Comparison, number: f64) -> Term<'static> {
    let kind = if column == 1 { ValueKind::Float } else { ValueKind::Int };
    Term::Test { column: ColumnBy::Place(column), comparison, against: Against::Number(kind, number) }
}

/// Nanoseconds of `what`, at best of five times `count`.
fn nanos<R: PartialEq + std::fmt::Debug>(count: u32, expected: R, mut what: impl FnMut() -> R) -> f64 {
    (0..5).fold(f64::INFINITY, |best, _| {
        let start = Instant::now();
        for _ in 0..count {
            let found = what();
            assert_eq!(found, expected);
        }
        best.min(start.elapsed().as_secs_f64() * 1e9 / f64::from(count))
    })
}

/// What each kind of search costs on so many rows, in ns.
fn searches(rows: u32, count: u32) -> Vec<(&'static str, f64)> {
    let contents = searched(rows);
    let contents = black_box(&contents);
    let (last, highest) = (rows - 1, f64::from(rows));
    let first = |condition: &[Term<'_>]| Search::new(contents, condition, None).expect("it can be looked for").first(0);
    let highest = black_box(highest);
    let loops = |both: bool| {
        let (values, places) = (contents.column(1), contents.column(2));
        (0..values.len()).find(|&row| (!both || places[row] >= 0.0) && values[row] == highest).map(|row| row as u32)
    };
    let one = [test(1, Comparison::Is, highest)];
    let entry = [test(0, Comparison::Is, entry(By::Sparse, last))];
    // The first holds for every row, so neither spares the other.
    let two = [test(2, Comparison::AtLeast, 0.0), test(1, Comparison::AtLeast, highest), Term::And];
    // Here only the last block has a row for the one that leaves out most, whichever is named first.
    let rare = [test(2, Comparison::AtLeast, 0.0), test(1, Comparison::Is, highest), Term::And];
    vec![
        ("a loop over the cells", nanos(count, Some(last), || loops(false))),
        ("the first that is", nanos(count, Some(last), || first(&one))),
        ("a loop, two columns", nanos(count, Some(last), || loops(true))),
        ("the first of two", nanos(count, Some(last), || first(&two))),
        ("the first of two, one rare", nanos(count, Some(last), || first(&rare))),
        ("an entry of the index", nanos(count.max(1_000), Some(last), || first(&entry))),
        ("how many are", nanos(count, 1, || Search::new(contents, &one, None).expect("it can be looked for").count())),
    ]
}

/// What a script does as the run begins.
type Script = dyn Fn(&mut HookRun<'_>) + Send + Sync;

#[derive(Clone)]
struct Code(Arc<Script>);

impl Hooks for Code {
    fn call(&mut self, _call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        (self.0)(run);
        Ok(None)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

/// Microseconds each kind of change by code takes on a table of so many rows, best of five runs.
fn changes(rows: u32) -> Vec<(&'static str, f64)> {
    let found: Arc<Mutex<Vec<(&'static str, f64)>>> = Arc::default();
    let sink = found.clone();
    let mut model = ModelDescription::new();
    let contents = searched(rows);
    model.set_classes(contents.shape().classes().clone());
    let (_, table) = model.add_table(TableDescription { row_limit: 2 * rows + 1_000, ..TableDescription::new("Values", contents) });
    let new: Vec<f64> = (0..1_000).flat_map(|n| [entry(By::Sparse, rows + n), 1.0, 1.0]).collect();
    model.set_hooks(Box::new(Code(Arc::new(move |run| {
        let mut timed = |what: &'static str, change: &dyn Fn(&mut HookRun<'_>, TableId)| {
            let start = Instant::now();
            change(run, table);
            let wall = start.elapsed().as_secs_f64() * 1e6;
            let mut found = sink.lock().expect("nothing panicked");
            match found.iter_mut().find(|(name, _)| *name == what) {
                Some((_, best)) => *best = best.min(wall),
                None => found.push((what, wall)),
            }
        };
        // The first change copies the rows from the model's, which isn't the table's to change.
        timed("the first change of a run", &|run, table| run.set_cell(table, 1, 0, 2.0).unwrap());
        timed("the first row taken", &|run, table| assert!(run.take_row(table, false).unwrap().is_some()));
        timed("a row deleted in the middle", &|run, table| run.delete_row(table, rows / 2).unwrap());
        timed("1,000 rows appended at once", &|run, table| run.insert_rows(table, None, 3, &new).unwrap());
        timed("the same, one by one deleted", &|run, table| (0..1_000).for_each(|_| run.delete_row(table, run.table(table).unwrap().rows() - 1).unwrap()));
        timed("1,000 inserted in the middle", &|run, table| run.insert_rows(table, Some(rows / 2), 3, &new).unwrap());
        timed("every second deleted", &|run, table| run.delete_rows(table, (0..rows).step_by(2).collect()).unwrap());
        timed("sorted", &|run, table| run.sort_table(table, &[SortBy { column: ColumnBy::Place(1), descending: false }], &|_| None).unwrap());
        timed("a column added up", &|run, table| assert!(run.column_figure(table, ColumnBy::Place(1), ColumnFigure::Sum).unwrap().is_some()));
    }))));
    model.set_lifecycle_hook(Lifecycle::BeforeInit, Some(0));
    for _ in 0..5 {
        model.build(0).init().unwrap();
    }
    let found = std::mem::take(&mut *found.lock().expect("nothing panicked"));
    found
}

/// Prints what each does on tables of each size, a line for each.
fn print(sizes: &[u32], figures: &[Vec<(&str, f64)>]) {
    println!("{:<32}{}", "rows", sizes.iter().map(|rows| format!("{rows:>12}")).collect::<String>());
    for (line, (name, _)) in figures[0].iter().enumerate() {
        println!("{name:<32}{}", figures.iter().map(|figures| format!("{:>12.1}", figures[line].1)).collect::<String>());
    }
    println!();
}

fn main() {
    let without = model(None);
    if !std::env::args().any(|arg| arg == "--bench") {
        let hour = SimTime::from_secs(3_600);
        let (mus, events, _) = measure(&without, hour);
        for (by, name) in WAYS {
            assert!(alone(by, 10, 100) > 0.0);
            let found = measure(&model(Some((by, 1_000))), hour);
            assert_eq!((found.0, found.1), (mus, events), "by {name}, the run is the same");
        }
        let (mus, events, _) = measure(&ordered(None), hour);
        let found = measure(&ordered(Some(10)), hour);
        assert_eq!((found.0, found.1), (mus, events), "by orders, the run is the same");
        assert_eq!(searches(1_000, 1).len(), 7);
        assert_eq!(changes(1_000).len(), 9);
        println!("tables: a time read from a table by any entry, and orders, give the run its line and its Source would");
        return;
    }
    println!("A search on a table's rows, ns, best of 5");
    print(&SIZES, &SIZES.map(|rows| searches(rows, (10_000_000 / rows).min(100_000))));
    println!("A change by code, µs, best of 5");
    print(&SIZES[1..], &[changes(SIZES[1]), changes(SIZES[2])]);
    if std::env::args().any(|arg| arg == "searches") {
        return;
    }

    let best = |mut one: Box<dyn FnMut() -> f64>| (0..5).map(|_| one()).fold(f64::INFINITY, f64::min);

    println!("A lookup alone, ns, over a million rows visited all over the table, best of 5");
    println!("{:<24}{:>10}{:>10}{:>10}", "row found by", 10, 1_000, 100_000);
    for (by, name) in WAYS {
        let figures = SIZES.map(|rows| best(Box::new(move || alone(by, rows, 1_000_000))));
        println!("{name:<24}{:>10.1}{:>10.1}{:>10.1}", figures[0], figures[1], figures[2]);
    }

    let length = SimTime::from_secs(5 * 86_400);
    let runs: Vec<(&str, Vec<ModelDescription>)> = WAYS.iter().map(|&(by, name)| (name, SIZES.iter().map(|&rows| model(Some((by, rows)))).collect())).collect();
    // One of each after the other, over again, so a machine slowing down slows all alike.
    let mut fixed = f64::INFINITY;
    let mut walls = vec![[f64::INFINITY; 3]; runs.len()];
    let (mus, events, _) = measure(&without, length);
    for _ in 0..7 {
        fixed = fixed.min(measure(&without, length).2);
        for ((name, models), best) in runs.iter().zip(&mut walls) {
            for (model, best) in models.iter().zip(best) {
                let (found_mus, found_events, wall) = measure(model, length);
                assert_eq!((found_mus, found_events), (mus, events), "by {name}, the run is the same");
                *best = best.min(wall);
            }
        }
    }
    let per_mu = |wall: f64| wall * 1e9 / mus as f64;
    println!("\nA process time read in a run of {events} events, ns an MU over a time written in the line ({:.1} ns an MU in all), best of 7", per_mu(fixed));
    println!("{:<24}{:>10}{:>10}{:>10}", "row found by", 10, 1_000, 100_000);
    for ((name, _), walls) in runs.iter().zip(&walls) {
        let figures = walls.map(|wall| per_mu(wall) - per_mu(fixed));
        println!("{name:<24}{:>10.1}{:>10.1}{:>10.1}", figures[0], figures[1], figures[2]);
    }

    let length = SimTime::from_secs(20 * 86_400);
    let (without, with) = (ordered(None), SIZES.map(|rows| ordered(Some(rows))));
    let (mus, events, _) = measure(&without, length);
    let (mut fixed, mut walls) = (f64::INFINITY, [f64::INFINITY; 3]);
    for _ in 0..7 {
        fixed = fixed.min(measure(&without, length).2);
        for (model, best) in with.iter().zip(&mut walls) {
            let (found_mus, found_events, wall) = measure(model, length);
            assert_eq!((found_mus, found_events), (mus, events), "by orders, the run is the same");
            *best = best.min(wall);
        }
    }
    let per_mu = |wall: f64| wall * 1e9 / mus as f64;
    let figures = walls.map(|wall| per_mu(wall) - per_mu(fixed));
    println!("\nAn order list worked off, an MU an order, ns an MU over a Source of one kind ({:.1} ns an MU in all), best of 7", per_mu(fixed));
    println!("{:<24}{:>10}{:>10}{:>10}", "orders", 10, 1_000, 100_000);
    println!("{:<24}{:>10.1}{:>10.1}{:>10.1}", "", figures[0], figures[1], figures[2]);
}
