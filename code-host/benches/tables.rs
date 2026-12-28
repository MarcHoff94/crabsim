//! What reading a table costs user code (ADR 0044), by each kind of entry, on tables of 10, 1,000
//! and 100,000 rows, as WebAssembly and natively: `cargo bench -p crabsim-code --bench tables`,
//! under a minute.
//!
//! One call looks a cell up many times over (`look` in `tests/modules/tables`), each time finding
//! its row by an entry and reading the cell, so a lookup is two calls of crabsim, and one where
//! the row's place is known. `column` reads a whole column in one call. A search (ADR 0047) is one
//! call too, here for what only the last row has, and one that reads the cell found.
//!
//! `cargo test --all-targets` runs this without `--bench`: then it only checks that both ways read
//! the same.

#[path = "../tests/modules/tables/src/lib.rs"]
mod tables;

use crabsim::hooks::{Hook, ObjectHooks};
use crabsim::flows::FailureProfile;
use crabsim::random_numbers::Distribution;
use crabsim::tables::{Column, Contents, Shape};
use crabsim::{ClassTree, ModelDescription, MuKind, SimTime, TableDescription, Type};
use crabsim_code::{Code, Library, LogLine, Options};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const SIZES: [u32; 3] = [10, 1_000, 100_000];

/// How a row is found, as `look` names it, with the type its table's row index has for it.
const WAYS: [(&str, &str); 6] = [
    ("place", "the row's place"),
    ("object", "an object"),
    ("class", "a class"),
    ("mu", "the MU, by its class"),
    ("number", "a number"),
    ("name", "a name"),
];

/// What is asked of a whole table, as `look` names it.
const SEARCHES: [(&str, &str); 6] = [
    ("find", "the first that is"),
    ("find both", "the first of two"),
    ("find entry", "an entry of the index"),
    ("count", "how many are"),
    ("sum", "a column added up"),
    ("column", "a whole column read"),
];

/// A Source and a Station whose code on entry looks the table up by `how`, `count` times.
fn model(wasm: Option<&[u8]>, how: &str, rows: u32, count: u64) -> (ModelDescription, Arc<Mutex<Vec<String>>>) {
    let mut model = ModelDescription::new();
    let source = model.add_source(SimTime::from_secs(10));
    let station = model.add_station(SimTime::from_secs(1), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let drain = model.add_drain();
    model.connect(source, station);
    model.connect(station, drain);
    let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_mu_kind(source, kind);
    model.set_texts((0..rows).map(|row| format!("entry {row}")).collect());
    let classes = Arc::new(ClassTree { names: (0..rows).map(|row| format!("class {row}")).collect(), parents: vec![None; rows as usize], mu_kinds: vec![0, 5], objects: Vec::new() });
    model.set_classes(classes.clone());
    let ty = match how {
        "object" => Type::Object(None),
        "class" | "mu" => Type::Class(None),
        "name" => Type::String,
        _ => Type::Int,
    };
    let shape = Shape::new(vec![Column::named("Entry", ty), Column::named("Value", Type::Float)], Some(0), classes).expect("the columns fit");
    let cells: Vec<f64> = (0..rows).flat_map(|row| [f64::from(row), f64::from(row) * 0.5]).collect();
    let (table, _) = model.add_table(TableDescription::new("Values", Contents::new(shape, &cells).expect("the rows fit")));
    let mut library = Library::new();
    match wasm {
        Some(bytes) => library.load_wasm("tables", bytes).unwrap(),
        None => library.add_native(crabsim_guest::native_module!("tables", [tables::look])).unwrap(),
    };
    let with = json!({"table": "Values", "how": how, "count": count});
    let binding = library.bind("tables.look", with.as_object().unwrap(), &|name| (name == "Values").then_some(table)).unwrap();
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = lines.clone();
    let options = Options { log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))), fuel_per_call: u64::MAX, ..Options::default() };
    let code = Code::new(Arc::new(library), vec![binding], &model, options).expect("the module runs");
    model.set_hooks(Box::new(code));
    model.set_object_hooks(station, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    (model, lines)
}

/// Seconds a call takes at best of five, after one that isn't counted, and what the code logged.
fn measure(wasm: Option<&[u8]>, how: &str, rows: u32, count: u64) -> (f64, Vec<String>) {
    let (model, lines) = model(wasm, how, rows, count);
    let mut run = model.build(0);
    run.init().unwrap();
    let mut best = f64::INFINITY;
    for call in 0..6 {
        // An MU comes in every 10 s, the first at once or after 10 s.
        let start = Instant::now();
        run.advance_to(SimTime::from_secs(10 * (call + 1) + 5)).unwrap();
        let wall = start.elapsed().as_secs_f64();
        if call > 0 {
            best = best.min(wall);
        }
    }
    (best, std::mem::take(&mut lines.lock().unwrap()))
}

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/modules/tables");
    let wasm = std::fs::read(crabsim_code::testing::build(&dir, "tables")).unwrap();
    if !std::env::args().any(|arg| arg == "--bench") {
        for (how, _) in WAYS.into_iter().chain(SEARCHES) {
            let (code, native) = (measure(Some(&wasm), how, 1_000, 10).1, measure(None, how, 1_000, 10).1);
            assert!(code.len() >= 5 && code == native, "{how}: {code:?} {native:?}");
        }
        println!("tables: code reads the same by any entry, in WebAssembly and natively");
        return;
    }
    for (name, wasm) in [("WebAssembly", Some(&*wasm)), ("natively", None)] {
        println!("A cell looked up by code, {name}, ns a lookup over 300,000 all over the table, best of 5");
        println!("{:<24}{:>10}{:>10}{:>10}", "row found by", 10, 1_000, 100_000);
        for (how, words) in WAYS {
            let count = 300_000;
            let figures = SIZES.map(|rows| (measure(wasm, how, rows, count).0 - measure(wasm, "nothing", rows, count).0) * 1e9 / count as f64);
            println!("{words:<24}{:>10.1}{:>10.1}{:>10.1}", figures[0], figures[1], figures[2]);
        }
        println!("\nA whole table asked, {name}, ns a call, best of 5");
        for (how, words) in SEARCHES {
            let figures = SIZES.map(|rows| {
                let count = u64::from(10_000_000 / rows).min(20_000);
                measure(wasm, how, rows, count).0 * 1e9 / count as f64
            });
            println!("{words:<24}{:>10.0}{:>10.0}{:>10.0}", figures[0], figures[1], figures[2]);
        }
        println!();
    }
}
