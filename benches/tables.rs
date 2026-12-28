//! What reading a table by index costs (ADR 0044), by each kind of entry, on tables of 10, 1,000
//! and 100,000 rows: `cargo bench --bench tables`, under a minute.
//!
//! First the lookups alone, visiting rows all over the table, so the larger tables' figures hold
//! the memory's own slowness too. Then a run whose Stations take each MU's process time from the
//! table, against the same run with the time written in the line: every cell holds that time, so
//! both runs are the same, event for event, and the difference is the lookup. Last a run whose
//! Sources work off an order list of so many rows, against the same run with Sources of one MU kind.
//!
//! `cargo test --all-targets` runs this without `--bench`: then it only checks that they are the
//! same.

use crabsim::attributes::SourceValue;
use crabsim::flows::FailureProfile;
use crabsim::random_numbers::Distribution;
use crabsim::rules::{LineTime, TimeLine, TimeRules};
use crabsim::tables::{Column, ColumnAt, Contents, RowAt, Shape, TableAt, Value};
use crabsim::{ClassTree, Lookup, ModelDescription, MuKind, SimTime, SourceOrders, TableDescription, Type};
use std::hint::black_box;
use std::sync::Arc;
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
        println!("tables: a time read from a table by any entry, and orders, give the run its line and its Source would");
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
