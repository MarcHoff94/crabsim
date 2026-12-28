//! Tables in user code (ADR 0044): the module `tests/modules/tables` as WebAssembly and natively,
//! reading cells by what heads them, finding, sorting and changing rows, and Reset and checkpoints with its changes.

mod common;
#[path = "modules/tables/src/lib.rs"]
mod tables;

use crabsim::hooks::{Hook, Lifecycle, ObjectHooks};
use crabsim::random_numbers::Distribution;
use crabsim::tables::{Column, Contents, Shape, EMPTY};
use crabsim::attributes::Texts;
use crabsim::{ClassTree, CodeFiles, CsvForm, CsvWrites, FailureProfile, FileFound, ModelFiles, SetTo, ModelDescription, MuKind, SimTime, SimulationRun, SourceOrders, TableDescription, TableId, Type};
use crabsim_code::{Code, Library, LogLine, Options};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

/// A Source of sedans every 10 s, a Station `Fork` of 1 s and a Drain; a sedan is a `Body`.
struct Shop {
    model: ModelDescription,
    classes: Arc<ClassTree>,
    station: u32,
    log: Arc<Mutex<Vec<String>>>,
}

const BODY: f64 = 1.0;
const LID: f64 = 2.0;

fn shop() -> Shop {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let station = model.add_station(secs(1), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let drain = model.add_drain();
    for (id, name) in [(source, "Source"), (station, "Fork"), (drain, "Drain")] {
        model.set_name(id, name);
    }
    model.connect(source, station);
    model.connect(station, drain);
    let kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_mu_kind(source, kind);
    model.set_texts(["", "red", "plain"].map(String::from).to_vec());
    let classes = Arc::new(ClassTree {
        names: ["MU", "Body", "Lid", "Sedan"].map(String::from).to_vec(),
        parents: vec![None, Some(0), Some(0), Some(1)],
        mu_kinds: vec![0, 3],
        objects: Vec::new(),
    });
    model.set_classes(classes.clone());
    Shop { model, classes, station, log: Arc::default() }
}

impl Shop {
    fn table(&mut self, name: &str, columns: Vec<Column>, cells: &[f64]) -> TableDescription {
        TableDescription::new(name, Contents::new(Shape::new(columns, Some(0), self.classes.clone()).unwrap(), cells).unwrap())
    }

    /// Times by class down and Station across: a body 20 s, a lid none.
    fn add_times(&mut self) {
        let columns = vec![Column::named("Class", Type::Class(None)), Column::of_object(self.station, "Fork", Type::Time)];
        let times = self.table("Times", columns, &[BODY, 20_000.0, LID, EMPTY]);
        let (object, _) = self.model.add_table(times);
        self.model.set_name(object, "Times");
    }

    /// Orders 1 to 3.
    fn add_orders(&mut self, reset_to_default: bool) -> TableId {
        let columns = vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Int), Column::named("Kind", Type::String)];
        let mut orders = self.table("Orders", columns, &[1.0, 10.0, 2.0, 2.0, 20.0, 2.0, 3.0, 30.0, 2.0]);
        orders.reset_to_default = reset_to_default;
        let (object, table) = self.model.add_table(orders);
        self.model.set_name(object, "Orders");
        table
    }

    /// The module with these of its functions, the n-th being hook function n.
    fn give_code(&mut self, native: bool, functions: &[(&str, serde_json::Value)]) {
        let mut library = Library::new();
        if native {
            library.add_native(crabsim_guest::native_module!("tables", [tables::reads, tables::orders, tables::restore, tables::own, tables::time, tables::searches, tables::list, tables::in_vain, tables::next_order, tables::files, tables::list_files])).unwrap();
        } else {
            library.load_wasm("tables", common::tables()).unwrap();
        }
        let sink = self.log.clone();
        let options = Options {
            log: Some(Arc::new(move |line: &LogLine| sink.lock().unwrap().push(line.message.clone()))),
            attributes: vec!["times".to_string()],
            ..Options::default()
        };
        let named = |name: &str| (0..self.model.object_count()).find(|&id| self.model.name(id) == Some(name));
        let bindings = functions.iter().map(|(function, with)| library.bind(function, with.as_object().unwrap(), &named).unwrap()).collect();
        let code = Code::new(Arc::new(library), bindings, &self.model, options).unwrap();
        self.model.set_hooks(Box::new(code));
    }

    fn on_entry(&mut self) {
        self.model.set_object_hooks(self.station, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    }

    fn logged(&self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap())
    }
}

fn first_column(run: &SimulationRun, table: TableId) -> Vec<f64> {
    run.tables().unwrap().get(table).unwrap().column(0).to_vec()
}

#[test]
fn code_reads_a_cell_by_place_object_class_mu_and_name() {
    for native in [false, true] {
        let mut shop = shop();
        shop.add_times();
        shop.give_code(native, &[("tables.reads", json!({"times": "Times"}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(11)).unwrap();
        assert_eq!(
            shop.logged()[..9],
            [
                "Some(Table) 2 rows, 2 columns, None",
                "Sedan Some(Row(0)) Some(Column(1))",
                "Some(Time(20000)) Some(Time(20000)) Some(Time(20000))",
                "None None",
                "None None None",
                "[Some(Time(20000)), None]",
                "[Some(1.0), Some(20000.0)]",
                "[] []",
                "None",
            ],
            "native: {native}"
        );
    }
}

#[test]
fn code_changes_rows_and_reset_puts_them_back_unless_they_are_to_stay() {
    for native in [false, true] {
        for reset_to_default in [true, false] {
            let mut shop = shop();
            let orders = shop.add_orders(reset_to_default);
            shop.give_code(native, &[("tables.orders", json!({"orders": "Orders"}))]);
            shop.on_entry();
            let mut run = shop.model.build(0);
            run.init().unwrap();
            run.advance_to(secs(15)).unwrap();
            assert_eq!(
                shop.logged(),
                [
                    "Some(7) of Some(\"new\")",
                    "[Some(2), Some(3), Some(4)] Some(Row(1))",
                    "table \"Orders\": row #3 has 4 in its row index already, and two rows can't have the same",
                    "table \"Orders\": 1.5 is no Int, which column \"Pieces\" holds",
                    "the table has no such column",
                    "the table has no such row",
                    "table \"Orders\" has 3 columns, and the row has 1 values",
                    "table \"Orders\" has 3 rows, no row #100",
                ],
                "native: {native}"
            );
            let copy = run.clone();
            run.advance_to(secs(25)).unwrap();
            assert_eq!(first_column(&run, orders), [3.0, 4.0, 5.0]);
            assert_eq!(first_column(&copy, orders), [2.0, 3.0, 4.0], "a checkpoint keeps its own");
            run.reset();
            assert_eq!(first_column(&run, orders), if reset_to_default { [1.0, 2.0, 3.0] } else { [3.0, 4.0, 5.0] });
        }
    }
}

#[test]
fn code_finds_sorts_and_changes_several_rows() {
    for native in [false, true] {
        let mut shop = shop();
        let orders = shop.add_orders(true);
        shop.give_code(native, &[("tables.searches", json!({"orders": "Orders"}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(15)).unwrap();
        assert_eq!(
            shop.logged(),
            [
                "[Some(6), Some(1), Some(2), Some(3), Some(4), Some(5)]",
                "Some(4) Some(5)",
                "Some(5) None",
                "[Row(0), Row(3), Row(4)]",
                "3 4 1",
                "Some(125) Some(25.0)",
                "Some(5) Some(60) None",
                "None None",
                "[Some(3), Some(2), Some(1), Some(4), Some(5), Some(6)]",
                "[Some(5), Some(10), Some(20), Some(30), Some(60), None]",
                "[Some(4), Some(2), Some(3)] Some(Row(2))",
                "Some(4) Some(\"red\") Some(3) None",
                "no column: table \"Orders\": there is no column \"Due\"",
                "type: table \"Orders\": column \"Pieces\" holds Int, and 10000 is of type Time",
                "no row: the table has no such row",
                "type: table \"Orders\": column \"Pieces\" holds Int, and only a String contains a text",
                "taken: table \"Orders\": two of the new rows have 7 in the row index, and two rows can't have the same",
                "other: row 2 of the new ones has 0 values, and those before it 1",
                "no row: table \"Orders\" has 1 rows, no row #2",
                "no row: table \"Orders\" has 1 rows, no row #2",
                "no column: table \"Orders\": there is no column \"Due\"",
                "type: table \"Orders\": column \"Kind\" holds String, which can't be added up or compared",
                "other: the model has no table 99",
                "0 None None None",
            ],
            "native: {native}"
        );
        assert_eq!(first_column(&run, orders), Vec::<f64>::new());
    }
}

#[test]
fn code_has_the_same_functions_for_a_list() {
    for native in [false, true] {
        let mut shop = shop();
        let times = TableDescription::new("Fork.times", Contents::new(Shape::new(vec![Column::named("", Type::Time)], None, shop.classes.clone()).unwrap(), &[EMPTY]).unwrap());
        let times = shop.model.add_inner_table(times);
        shop.model.set_object_attributes(shop.station, vec![(0, f64::from(times))]);
        shop.give_code(native, &[("tables.list", json!({}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(15)).unwrap();
        assert_eq!(
            shop.logged(),
            [
                "[Some(Time(6000)), None, Some(Time(9000)), Some(Time(5000)), Some(Time(7000))] 5 false",
                "Some(Row(2)) [Row(0), Row(3)]",
                "1 Some(Time(27000)) Some(Time(6750))",
                "[Some(Time(7000)), Some(Time(6000)), Some(Time(1000)), None] Some(Time(1000)) Some(Time(7000))",
                "Some(Time(1000)) None Some(Time(6000))",
                "None 0",
                "table \"Fork.times\": -1000 is no Time, which column \"\" holds",
            ],
            "native: {native}"
        );
    }
}

#[test]
fn code_deletes_the_orders_a_source_has_done() {
    for native in [false, true] {
        let mut shop = shop();
        let shape = Shape::new(vec![Column::named("Product", Type::Class(None)), Column::named("Count", Type::Int)], None, shop.classes.clone()).unwrap();
        // Two orders of a sedan each, in a table with room for three.
        let orders = TableDescription { row_limit: 3, ..TableDescription::new("Orders", Contents::new(shape, &[3.0, 1.0, 3.0, 1.0]).unwrap()) };
        let (object, table) = shop.model.add_table(orders);
        shop.model.set_name(object, "Orders");
        shop.model.set_source_orders(0, Some(SourceOrders { table, product: 0, count: 1, start: None, values: Vec::new(), repeat: false }));
        shop.give_code(native, &[("tables.next_order", json!({"source": "Source", "orders": "Orders"}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(1_005)).unwrap();
        let logged = shop.logged();
        assert_eq!((logged.len(), logged[0].as_str(), logged[1].as_str()), (100, "Row(1) Some(Row(0)) None 2", "Row(1) Some(Row(0)) None 2"), "native: {native}");
        assert!(logged[1..].iter().all(|line| *line == logged[1]), "{logged:?}");
    }
}

/// A folder of three files, and rows as lines of numbers parted by commas, texts by their values.
struct Folder;

impl ModelFiles for Folder {
    fn place(&self, name: &str) -> Result<Arc<str>, String> {
        if name.starts_with("..") { Err(format!("{name} lies outside the models folder")) } else { Ok(name.into()) }
    }

    fn read(&self, file: &str) -> Result<Option<FileFound>, String> {
        let text = match file {
            "orders.csv" => "7,1,2\n8,2,2\n",
            "bad.csv" => "7,1,2\n8,two,2\n",
            "times.csv" => "4000\n5000\n",
            _ => return Ok(None),
        };
        Ok(Some(FileFound { bytes: text.as_bytes().into(), modified: None }))
    }
}

impl CsvForm for Folder {
    fn rows(&self, _: TableId, bytes: &[u8]) -> Result<Vec<SetTo>, String> {
        let lines = (1..).zip(std::str::from_utf8(bytes).unwrap().lines());
        let cell = |line: usize, cell: &str| if cell.is_empty() { Ok(EMPTY) } else { cell.parse().map_err(|_| format!(", line {line}: `{cell}` is no number")) };
        lines.flat_map(|(line, text)| text.split(',').map(move |text| cell(line, text).map(SetTo::Number)).collect::<Vec<_>>()).collect()
    }

    fn text(&self, _: TableId, rows: &Contents, _: Option<&Texts>) -> Result<String, String> {
        let row = |row| (0..rows.columns()).map(|column| rows.cell(column, row).map_or(String::new(), |cell| cell.to_string())).collect::<Vec<_>>().join(",") + "\n";
        Ok((0..rows.rows()).map(row).collect())
    }
}

#[test]
fn code_reads_and_writes_csv_files() {
    for native in [false, true] {
        for writes in [CsvWrites::PerRun, CsvWrites::Never] {
            let mut shop = shop();
            let columns = ["Order", "Pieces", "Kind"].map(|name| Column::named(name, if name == "Kind" { Type::String } else { Type::Int })).to_vec();
            let mut orders = shop.table("Orders", columns, &[]);
            orders.csv.file = Some("done.csv".into());
            orders.csv.writes = writes;
            let (object, _) = shop.model.add_table(orders);
            shop.model.set_name(object, "Orders");
            shop.model.set_files(CodeFiles::new(Arc::new(Folder)));
            shop.model.set_csv_form(Arc::new(Folder));
            shop.give_code(native, &[("tables.files", json!({"orders": "Orders"}))]);
            shop.on_entry();
            let mut run = shop.model.build(0);
            run.init().unwrap();
            run.advance_to(secs(11)).unwrap();
            let logged = [
                "[Some(7), Some(8)]",
                "left-3.csv isn't written: table \"Orders\" never writes files",
                "[Some(7), Some(8), Some(9)]",
                "no file: there is no file none.csv",
                "bad file: bad.csv, line 2: `two` is no number",
                "not allowed: ../orders.csv lies outside the models folder",
            ];
            let expected: Vec<&str> = logged.into_iter().filter(|line| writes == CsvWrites::Never || !line.starts_with("left")).collect();
            assert_eq!(shop.logged(), expected);
            let written = run.take_written_files();
            let written: Vec<(&str, &str)> = written.iter().map(|written| (&*written.file, &*written.text)).collect();
            let text = "7,1,2\n8,2,2\n9,,3\n";
            let expected: &[(&str, &str)] = if writes == CsvWrites::Never { &[] } else { &[("left-3.csv", text), ("done.csv", text)] };
            assert_eq!(written, expected);
        }
    }
}

#[test]
fn a_list_reads_and_writes_csv_files() {
    for native in [false, true] {
        let mut shop = shop();
        let shape = Shape::new(vec![Column::named("", Type::Time)], None, shop.classes.clone()).unwrap();
        let times = shop.model.add_inner_table(TableDescription::new("Fork.times", Contents::none(shape)));
        shop.model.set_object_attributes(shop.station, vec![(0, f64::from(times))]);
        shop.model.set_files(CodeFiles::new(Arc::new(Folder)));
        shop.model.set_csv_form(Arc::new(Folder));
        shop.give_code(native, &[("tables.list_files", json!({}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(15)).unwrap();
        assert_eq!(shop.logged(), ["[Some(Time(4000)), Some(Time(5000))]", "table \"Fork.times\" remembers no CSV file: name one, such as \"orders.csv\""]);
        assert_eq!(run.take_written_files().iter().map(|written| &*written.text).collect::<Vec<_>>(), ["4000\n5000\n"]);
    }
}

#[test]
fn searches_over_and_over_run_out_of_fuel() {
    // 100,000 cells cost 12,500 instructions a search, so a call with ten million makes about 800.
    for (count, ends) in [(500, false), (100_000, true)] {
        let mut shop = shop();
        let columns = vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Int)];
        let cells: Vec<f64> = (0..100_000).flat_map(|order| [f64::from(order), 1.0]).collect();
        let orders = shop.table("Orders", columns, &cells);
        let (object, _) = shop.model.add_table(orders);
        shop.model.set_name(object, "Orders");
        shop.give_code(false, &[("tables.in_vain", json!({"table": "Orders", "count": count}))]);
        shop.on_entry();
        let mut run = shop.model.build(0);
        run.init().unwrap();
        let done = run.advance_to(secs(15)).map_err(|error| error.to_string());
        if ends {
            let message = done.unwrap_err();
            assert!(message.contains("tables.in_vain: ran out of fuel"), "{message}");
        } else {
            assert!(done.is_ok());
            assert_eq!(shop.logged(), ["0"]);
        }
    }
}

#[test]
fn code_puts_a_table_back_before_init_and_after_reset() {
    let mut shop = shop();
    let orders = shop.add_orders(false);
    shop.give_code(false, &[("tables.orders", json!({"orders": "Orders"})), ("tables.restore", json!({"orders": "Orders"}))]);
    shop.on_entry();
    shop.model.set_lifecycle_hook(Lifecycle::AfterReset, Some(1));
    let mut run = shop.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    assert_eq!(first_column(&run, orders), [2.0, 3.0, 4.0]);
    run.reset();
    // The model itself has these rows, no class: put back, the table is empty.
    assert_eq!(first_column(&run, orders), Vec::<f64>::new());
}

#[test]
fn code_reads_and_changes_a_table_in_an_attribute() {
    let mut shop = shop();
    let columns = vec![Column::named("Colour", Type::String), Column::named("Time", Type::Time)];
    let times = shop.table("Fork.times", columns, &[1.0, 4000.0]);
    let times = shop.model.add_inner_table(times);
    shop.model.set_object_attributes(shop.station, vec![(0, f64::from(times))]);
    shop.give_code(false, &[("tables.own", json!({}))]);
    shop.on_entry();
    let mut run = shop.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(25)).unwrap();
    assert_eq!(shop.logged()[..2], ["Some(Time(4000)) None", "Some(Time(9000)) None"]);
    assert_eq!(run.state().added_texts, Vec::<String>::new(), "a name only asked for is not kept");
}

#[test]
fn a_process_time_by_code_comes_from_a_table() {
    let mut shop = shop();
    shop.add_times();
    shop.give_code(false, &[("tables.time", json!({"times": "Times"}))]);
    shop.model.set_object_hooks(shop.station, ObjectHooks { process_time: Some(0), ..ObjectHooks::default() });
    let mut run = shop.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    let statistics = &run.state().objects[shop.station as usize].statistics;
    assert!((3..=5).contains(&statistics.mus_out), "one every 20 s, not every 10 s: {}", statistics.mus_out);
}
