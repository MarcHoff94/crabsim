//! CSV files by code (ADR 0047) at the run's and the live session's interface: read once until
//! Reset by every run that shares them, read back after writing them, and given out to be written
//! when shown time gets there.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crabsim::attributes::Texts;
use crabsim::files::WRITTEN_FILES_LIMIT;
use crabsim::random_numbers::Distribution;
use crabsim::tables::{Column, Contents, Shape, EMPTY};
use crabsim::{
    CallKind, ClassTree, Clock, CodeFiles, CsvForm, CsvWrites, Decision, FailureProfile, FileFound, Hook, HookCall, HookError, HookRun, Hooks, Lifecycle, LiveSession, ModelDescription, ModelFiles,
    ObjectHooks, RunError, SessionOutput, SetTo, SimTime, SimulationRun, TableDescription, TableEdit, TableError, TableErrorKind, TableId, Type, WrittenFile,
};

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

// ---------- A disk ----------

/// A models folder a test writes into, counting how often each file is read.
#[derive(Clone, Default)]
struct Disk(Arc<Mutex<(BTreeMap<String, String>, BTreeMap<String, usize>)>>);

impl Disk {
    fn with(file: &str, text: &str) -> Disk {
        let disk = Disk::default();
        disk.put(file, text);
        disk
    }

    fn put(&self, file: &str, text: &str) {
        self.0.lock().unwrap().0.insert(file.into(), text.into());
    }

    fn reads(&self, file: &str) -> usize {
        self.0.lock().unwrap().1.get(file).copied().unwrap_or(0)
    }
}

impl ModelFiles for Disk {
    fn place(&self, name: &str) -> Result<Arc<str>, String> {
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.contains("..") { Err(format!("{name} lies outside the models folder")) } else { Ok(name.into()) }
    }

    fn read(&self, file: &str) -> Result<Option<FileFound>, String> {
        let mut disk = self.0.lock().unwrap();
        *disk.1.entry(file.into()).or_default() += 1;
        if file == "locked.csv" {
            return Err("another program has it open".into());
        }
        Ok(disk.0.get(file).map(|text| FileFound { bytes: text.as_bytes().into(), modified: None }))
    }
}

/// `order;name` a line, without headings.
struct Lines;

impl CsvForm for Lines {
    fn rows(&self, _: TableId, bytes: &[u8]) -> Result<Vec<SetTo>, String> {
        let mut cells = Vec::new();
        for (line, text) in (1..).zip(std::str::from_utf8(bytes).unwrap().lines()) {
            let (order, name) = text.split_once(';').ok_or(format!(", line {line}: no separator"))?;
            cells.push(SetTo::Number(order.parse().map_err(|_| format!(", line {line}: `{order}` is no Int"))?));
            cells.push(if name.is_empty() { SetTo::Number(EMPTY) } else { SetTo::Text(name.into()) });
        }
        Ok(cells)
    }

    fn text(&self, _: TableId, rows: &Contents, texts: Option<&Texts>) -> Result<String, String> {
        (0..rows.rows())
            .map(|row| {
                let order = rows.cell(0, row).ok_or(format!("row {} has no order", row + 1))?;
                let name = rows.cell(1, row).and_then(|name| texts?.text(name)).unwrap_or("");
                Ok(format!("{order};{name}\n"))
            })
            .collect()
    }
}

// ---------- A model ----------

type Script = dyn Fn(&HookCall, &mut HookRun<'_>) -> Result<(), TableError> + Send + Sync;

#[derive(Clone)]
struct Code(Arc<Script>);

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        (self.0)(call, run).map(|()| None).map_err(|error| HookError(error.reason))
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(self.clone())
    }
}

const ORDERS: TableId = 0;
const SPARE: TableId = 1;

/// A Source that sends an MU to a Drain every 10 s from 10 s on, `script` called for each and around
/// Init and Reset, and two tables of orders and their names: the first remembers `orders.csv`, holds
/// order 1 and writes as `writes` says, the second is empty and remembers no file.
fn model(files: Option<Arc<CodeFiles>>, writes: CsvWrites, script: impl Fn(&HookCall, &mut HookRun<'_>) -> Result<(), TableError> + Send + Sync + 'static) -> ModelDescription {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let station = model.add_station(SimTime::ZERO, FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let drain = model.add_drain();
    model.connect(source, station);
    model.connect(station, drain);
    model.set_texts(vec!["".into(), "first".into()]);
    let classes = Arc::new(ClassTree::default());
    model.set_classes(classes.clone());
    let table = |cells: &[f64]| Contents::new(Shape::new(vec![Column::named("Order", Type::Int), Column::named("Name", Type::String)], Some(0), classes.clone()).unwrap(), cells).unwrap();
    let mut orders = TableDescription::new("Orders", table(&[1.0, 1.0]));
    orders.csv.file = Some("orders.csv".into());
    orders.csv.writes = writes;
    model.add_table(orders);
    model.add_table(TableDescription { row_limit: 3, ..TableDescription::new("Spare", table(&[])) });
    model.set_csv_form(Arc::new(Lines));
    if let Some(files) = files {
        model.set_files(files);
    }
    model.set_hooks(Box::new(Code(Arc::new(script))));
    for moment in Lifecycle::ALL {
        model.set_lifecycle_hook(moment, Some(0));
    }
    model.set_object_hooks(drain, ObjectHooks { on_entry: Some(Hook::new(1)), ..ObjectHooks::default() });
    model
}

fn at_reset(call: &HookCall, moment: Lifecycle) -> bool {
    call.kind == CallKind::Lifecycle(moment)
}

fn enters(call: &HookCall) -> bool {
    matches!(call.kind, CallKind::Entry { .. })
}

/// The orders in a table now, by number.
fn orders(run: &SimulationRun, table: TableId) -> Vec<f64> {
    run.state().tables[table as usize].rows.column(0).to_vec()
}

fn names(written: &[WrittenFile]) -> Vec<(u64, &str, &str)> {
    written.iter().map(|written| (written.time.as_millis() / 1_000, &*written.file, &*written.text)).collect()
}

/// Orders `n` as code appends it, and writes them all.
fn append_and_write(run: &mut HookRun<'_>, order: f64, file: Option<&str>) -> Result<(), TableError> {
    run.append_row(ORDERS, &[order, EMPTY])?;
    run.write_csv(ORDERS, file).map(drop)
}

// ---------- Reading ----------

#[test]
fn a_run_keeps_what_it_read_until_reset() {
    let disk = Disk::with("orders.csv", "7;seven\n8;\n");
    let on_entry = |call: &HookCall, run: &mut HookRun<'_>| {
        if enters(call) || at_reset(call, Lifecycle::BeforeInit) { run.read_csv(ORDERS, None) } else { Ok(()) }
    };
    let mut run = model(Some(CodeFiles::new(Arc::new(disk.clone()))), CsvWrites::PerRun, on_entry).build(0);
    run.init().unwrap();
    assert_eq!(orders(&run, ORDERS), [7.0, 8.0]);
    let read = &run.files_read()[0];
    assert_eq!((&*read.file, read.found.as_ref().unwrap().as_ref().unwrap().bytes.as_ref()), ("orders.csv", &b"7;seven\n8;\n"[..]));

    // Changed on the disk, read again by the run and by a copy of it gone back to.
    let checkpoint = run.clone();
    disk.put("orders.csv", "9;nine\n");
    for (reads, mut run) in (1..).zip([run, checkpoint]) {
        run.advance_to(secs(25)).unwrap();
        assert_eq!((orders(&run, ORDERS), disk.reads("orders.csv")), (vec![7.0, 8.0], reads));
        let names: Vec<bool> = (0..2).map(|row| run.state().tables[0].rows.cell(1, row).is_some()).collect();
        assert_eq!(names, [true, false], "an empty cell stays empty");
        run.reset();
        assert_eq!((orders(&run, ORDERS), run.files_read().len()), (vec![1.0], 0), "Reset gives back the model's rows and forgets the file");
        run.init().unwrap();
        assert_eq!((orders(&run, ORDERS), disk.reads("orders.csv")), (vec![9.0], reads + 1));
    }
}

#[test]
fn a_file_that_was_not_there_stays_so_until_reset() {
    let disk = Disk::default();
    let script = |call: &HookCall, run: &mut HookRun<'_>| {
        if enters(call) {
            let error = run.read_csv(ORDERS, Some("./late.csv")).unwrap_err();
            assert_eq!((error.kind, error.reason.as_str()), (TableErrorKind::NoFile, "there is no file late.csv"));
        }
        if at_reset(call, Lifecycle::AfterReset) {
            run.read_csv(ORDERS, Some("late.csv"))?;
        }
        Ok(())
    };
    let mut run = model(Some(CodeFiles::new(Arc::new(disk.clone()))), CsvWrites::PerRun, script).build(0);
    run.init().unwrap();
    run.advance_to(secs(15)).unwrap();
    disk.put("late.csv", "4;\n");
    run.advance_to(secs(25)).unwrap();
    assert_eq!(run.files_read()[0].found, Ok(None), "the check that ran without it can say so");
    run.reset();
    assert_eq!((orders(&run, ORDERS), run.files_read().len()), (vec![4.0], 1), "the hook after Reset reads afresh");
    assert_eq!(disk.reads("late.csv"), 2);
}

#[test]
fn every_observation_reads_the_same_content_from_one_read() {
    let disk = Disk::with("orders.csv", "7;seven\n");
    let files = CodeFiles::new(Arc::new(disk.clone()));
    let script = |call: &HookCall, run: &mut HookRun<'_>| if enters(call) { run.read_csv(ORDERS, None) } else { Ok(()) };
    // Two variants, ten observations each.
    let variants = [model(Some(files.clone()), CsvWrites::PerRun, script), model(Some(files.clone()), CsvWrites::Never, script)];
    std::thread::scope(|scope| {
        for (variant, model) in variants.iter().enumerate() {
            for seed in 0..10 {
                let disk = &disk;
                scope.spawn(move || {
                    let mut run = model.build(seed);
                    run.init().unwrap();
                    run.advance_to(secs(15)).unwrap();
                    disk.put("orders.csv", &format!("{};changed\n", 100 * variant as u64 + seed));
                    run.advance_to(secs(35)).unwrap();
                    assert_eq!(orders(&run, ORDERS), [7.0]);
                });
            }
        }
    });
    assert_eq!(disk.reads("orders.csv"), 1);
    assert_eq!(files.read().len(), 1);
}

#[test]
fn a_run_made_again_with_what_it_read_goes_the_same_way() {
    let disk = Disk::with("orders.csv", "7;seven\n");
    let script = |call: &HookCall, run: &mut HookRun<'_>| {
        if !enters(call) {
            return Ok(());
        }
        run.read_csv(ORDERS, None)?;
        // Another file each time, there or not.
        run.read_csv(SPARE, Some(&format!("{}.csv", run.time().as_millis()))).or(Ok(()))
    };
    let mut first = model(Some(CodeFiles::new(Arc::new(disk.clone()))), CsvWrites::PerRun, script).build(3);
    first.init().unwrap();
    first.advance_to(secs(25)).unwrap();
    disk.put("orders.csv", "9;nine\n");
    disk.put("20000.csv", "1;\n");
    let files = CodeFiles::with_contents(Arc::new(disk.clone()), first.files_read().iter().cloned());
    let mut again = model(Some(files), CsvWrites::PerRun, script).build(3);
    again.init().unwrap();
    again.advance_to(secs(25)).unwrap();
    assert_eq!((again.state(), again.files_read()), (first.state(), first.files_read()));
    assert_eq!((disk.reads("orders.csv"), disk.reads("20000.csv")), (1, 1));
}

#[test]
fn a_run_reads_back_what_it_wrote_and_a_checkpoint_what_it_had_written_by_then() {
    let disk = Disk::with("orders.csv", "7;seven\n");
    for writes in [CsvWrites::PerRun, CsvWrites::Always, CsvWrites::Never] {
        let script = |call: &HookCall, run: &mut HookRun<'_>| {
            if enters(call) {
                let order = 100.0 + run.time().as_millis() as f64 / 1_000.0;
                append_and_write(run, order, None)?;
            }
            // The other table reads what this one wrote.
            if !at_reset(call, Lifecycle::BeforeReset) { run.read_csv(SPARE, Some("orders.csv")) } else { Ok(()) }
        };
        let mut run = model(Some(CodeFiles::new(Arc::new(disk.clone()))), writes, script).build(0);
        run.init().unwrap();
        assert_eq!(orders(&run, SPARE), [7.0]);
        run.advance_to(secs(15)).unwrap();
        assert_eq!(orders(&run, SPARE), [1.0, 110.0]);
        let mut earlier = run.clone();
        run.advance_to(secs(25)).unwrap();
        assert_eq!(orders(&run, SPARE), [1.0, 110.0, 120.0]);
        earlier.advance_to(secs(15)).unwrap();
        assert_eq!(orders(&earlier, SPARE), [1.0, 110.0]);
        earlier.advance_to(secs(25)).unwrap();
        assert_eq!(earlier.state(), run.state());
        run.reset();
        run.init().unwrap();
        assert_eq!(orders(&run, SPARE), [7.0], "nobody wrote it to the disk");
    }
}

// ---------- Refusals ----------

#[test]
fn a_refusal_says_what_is_wrong_and_changes_nothing() {
    let disk = Disk::with("orders.csv", "7;seven\n");
    disk.put("bad.csv", "5;five\nsix;6\n");
    disk.put("twice.csv", "5;a\n6;b\n5;c\n");
    disk.put("half.csv", "5.5;a\n");
    let told: Arc<Mutex<Vec<(TableErrorKind, String)>>> = Arc::default();
    let tell = told.clone();
    let script = move |call: &HookCall, run: &mut HookRun<'_>| {
        if at_reset(call, Lifecycle::BeforeInit) {
            let tell = |error: TableError| tell.lock().unwrap().push((error.kind, error.reason));
            for file in ["none.csv", "locked.csv", "bad.csv", "twice.csv", "half.csv", "../secret.csv"] {
                tell(run.read_csv(ORDERS, Some(file)).unwrap_err());
            }
            tell(run.write_csv(ORDERS, Some("../secret.csv")).unwrap_err());
            tell(run.read_csv(SPARE, None).unwrap_err());
            run.append_row(SPARE, &[EMPTY, EMPTY])?;
            tell(run.write_csv(SPARE, Some("empty.csv")).unwrap_err());
        }
        if at_reset(call, Lifecycle::BeforeReset) {
            let error = run.read_csv(ORDERS, None).unwrap_err();
            tell.lock().unwrap().push((error.kind, error.reason));
            run.write_csv(ORDERS, Some("left.csv"))?;
        }
        Ok(())
    };
    let mut run = model(Some(CodeFiles::new(Arc::new(disk))), CsvWrites::PerRun, script).build(0);
    run.init().unwrap();
    assert_eq!(orders(&run, ORDERS), [1.0]);
    run.reset();
    let told = told.lock().unwrap();
    let expected = [
        (TableErrorKind::NoFile, "there is no file none.csv"),
        (TableErrorKind::BadFile, "locked.csv can't be read: another program has it open"),
        (TableErrorKind::BadFile, "bad.csv, line 2: `six` is no Int"),
        (TableErrorKind::BadFile, "twice.csv: table \"Orders\": rows #1 and #3 have the same entry in the row index"),
        (TableErrorKind::BadFile, "half.csv: table \"Orders\": 5.5 is no Int, which column \"Order\" holds"),
        (TableErrorKind::NotAllowed, "../secret.csv lies outside the models folder"),
        (TableErrorKind::NotAllowed, "../secret.csv lies outside the models folder"),
        (TableErrorKind::Other, "table \"Spare\" remembers no CSV file: name one, such as \"orders.csv\""),
        (TableErrorKind::Other, "table \"Spare\" isn't written into empty.csv: row 1 has no order"),
        (TableErrorKind::Other, "the hook before Reset may only read and log"),
    ];
    for ((kind, reason), (expected_kind, expected)) in told.iter().zip(expected) {
        assert_eq!((*kind, reason.as_str()), (expected_kind, expected));
    }
    assert_eq!(told.len(), expected.len());
    assert_eq!(names(&run.take_written_files()), [(0, "left.csv", "1;first\n")], "a file changes nothing in the run, so the hook before Reset may write one");
}

#[test]
fn a_run_without_a_folder_refuses_both() {
    let script = |call: &HookCall, run: &mut HookRun<'_>| {
        if at_reset(call, Lifecycle::BeforeInit) {
            for error in [run.read_csv(ORDERS, None).unwrap_err(), run.write_csv(ORDERS, None).unwrap_err()] {
                assert_eq!(error.reason, "this run was given no folder for code's files");
            }
        }
        Ok(())
    };
    let mut run = model(None, CsvWrites::PerRun, script).build(0);
    run.init().unwrap();
    assert!(run.take_written_files().is_empty() && run.files_read().is_empty());
}

#[test]
fn a_file_with_more_rows_than_the_table_may_have_ends_the_run() {
    let files = CodeFiles::new(Arc::new(Disk::with("long.csv", "1;\n2;\n3;\n4;\n")));
    let script = |call: &HookCall, run: &mut HookRun<'_>| if enters(call) { run.read_csv(SPARE, Some("long.csv")).or(Ok(())) } else { Ok(()) };
    let mut run = model(Some(files), CsvWrites::PerRun, script).build(0);
    run.init().unwrap();
    let failure = run.advance_to(secs(15)).unwrap_err();
    assert!(matches!(failure.error, RunError::TableFull(_)), "{:?}", failure.error);
}

// ---------- Writing ----------

#[test]
fn a_run_gives_out_the_newest_of_each_file_or_every_write() {
    let script = |call: &HookCall, run: &mut HookRun<'_>| {
        if enters(call) {
            let order = 100.0 + run.time().as_millis() as f64 / 1_000.0;
            append_and_write(run, order, if order == 120.0 { Some("other.csv") } else { None })?;
        }
        Ok(())
    };
    let files = || Some(CodeFiles::new(Arc::new(Disk::default())));
    let mut run = model(files(), CsvWrites::Always, script).build(0);
    run.init().unwrap();
    run.advance_to(secs(35)).unwrap();
    let written = run.take_written_files();
    assert_eq!(names(&written), [(20, "other.csv", "1;first\n110;\n120;\n"), (30, "orders.csv", "1;first\n110;\n120;\n130;\n")]);
    assert!(written.iter().all(|written| written.writes == CsvWrites::Always && written.table == ORDERS));
    assert!(run.take_written_files().is_empty());

    let mut run = model(files(), CsvWrites::PerRun, script).build(0);
    run.give_every_write(true);
    run.init().unwrap();
    run.advance_to(secs(35)).unwrap();
    assert_eq!(run.take_written_files().iter().map(|written| (written.number, &*written.file)).collect::<Vec<_>>(), [(0, "orders.csv"), (1, "other.csv"), (2, "orders.csv")]);

    let mut run = model(files(), CsvWrites::Never, script).build(0);
    run.init().unwrap();
    run.advance_to(secs(35)).unwrap();
    assert!(run.take_written_files().is_empty());
}

#[test]
fn a_table_that_never_writes_says_so_once_a_run() {
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let tell = told.clone();
    let script = move |call: &HookCall, run: &mut HookRun<'_>| {
        if enters(call) {
            tell.lock().unwrap().extend(run.write_csv(ORDERS, None)?);
        }
        Ok(())
    };
    let mut run = model(Some(CodeFiles::new(Arc::new(Disk::default()))), CsvWrites::Never, script).build(0);
    for _ in 0..2 {
        run.init().unwrap();
        run.advance_to(secs(35)).unwrap();
        run.reset();
    }
    assert_eq!(*told.lock().unwrap(), ["orders.csv isn't written: table \"Orders\" never writes files"; 2]);
}

#[test]
fn a_run_that_names_a_new_file_each_time_is_refused_in_the_end() {
    let script = |call: &HookCall, run: &mut HookRun<'_>| {
        if at_reset(call, Lifecycle::BeforeInit) {
            for number in 0..WRITTEN_FILES_LIMIT {
                run.write_csv(ORDERS, Some(&format!("{number}.csv")))?;
            }
            assert_eq!(run.write_csv(ORDERS, Some("more.csv")).unwrap_err().reason, "more.csv isn't written: the run has written 1000 different files, the most it may");
            run.write_csv(ORDERS, Some("7.csv"))?;
        }
        Ok(())
    };
    let mut run = model(Some(CodeFiles::new(Arc::new(Disk::default()))), CsvWrites::PerRun, script).build(0);
    run.init().unwrap();
    assert_eq!(run.take_written_files().len(), WRITTEN_FILES_LIMIT);
}

#[test]
fn the_file_and_where_it_goes_are_changed_by_hand_and_stay_over_reset() {
    let script = |call: &HookCall, run: &mut HookRun<'_>| if enters(call) { run.write_csv(ORDERS, None).map(drop) } else { Ok(()) };
    let mut run = model(Some(CodeFiles::new(Arc::new(Disk::default()))), CsvWrites::Never, script).build(0);
    run.init().unwrap();
    run.edit_table(ORDERS, &TableEdit::CsvFile(Some("new.csv".into()))).unwrap();
    run.edit_table(ORDERS, &TableEdit::CsvWrites(CsvWrites::Always)).unwrap();
    for _ in 0..2 {
        run.advance_to(secs(15)).unwrap();
        assert_eq!(run.state().tables[ORDERS as usize].csv.file.as_deref(), Some("new.csv"));
        assert_eq!(run.take_written_files().iter().map(|written| (&*written.file, written.writes)).collect::<Vec<_>>(), [("new.csv", CsvWrites::Always)]);
        run.reset();
        run.init().unwrap();
    }
}

// ---------- Live sessions ----------

#[derive(Clone, Default)]
struct Wall(Arc<Mutex<Duration>>);

impl Clock for Wall {
    fn elapsed(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

/// A session of a model whose code appends an order a write, each MU, and before Reset writes what
/// is left.
struct Live {
    session: LiveSession,
    wall: Wall,
}

impl Live {
    fn new() -> Live {
        let script = |call: &HookCall, run: &mut HookRun<'_>| {
            let order = 100.0 + run.time().as_millis() as f64 / 1_000.0;
            if enters(call) {
                append_and_write(run, order, None)?;
            }
            if at_reset(call, Lifecycle::BeforeReset) { run.write_csv(ORDERS, Some("left.csv")).map(drop) } else { Ok(()) }
        };
        let wall = Wall::default();
        let build = move || model(Some(CodeFiles::new(Arc::new(Disk::default()))), CsvWrites::PerRun, script).build(0);
        Live { session: LiveSession::new(build, wall.clone()), wall }
    }

    /// Moves the clock, once the session has handled every command given so far.
    fn at(&self, secs: u64) {
        self.session.sync().unwrap();
        *self.wall.0.lock().unwrap() = Duration::from_secs(secs);
    }

    /// The times of the writes sent since last asked, with their file and how many orders are in it.
    fn written(&self) -> Vec<(u64, String, usize)> {
        self.session.sync().unwrap();
        let mut written = Vec::new();
        for output in self.session.outputs().try_iter() {
            match output {
                SessionOutput::Files(files) => written.extend(files.iter().map(|file| (file.time.as_millis() / 1_000, file.file.to_string(), file.text.lines().count()))),
                SessionOutput::Error(error) => panic!("{error}"),
                _ => {}
            }
        }
        written
    }
}

fn wrote(time: u64, orders: usize) -> (u64, String, usize) {
    (time, "orders.csv".into(), orders)
}

#[test]
fn a_session_sends_a_file_once_shown_time_gets_to_its_write() {
    let live = Live::new();
    live.session.start().unwrap();
    assert_eq!(live.written(), [], "the run is far ahead by now, and its files wait");
    live.at(9);
    assert_eq!(live.written(), []);
    live.at(10);
    assert_eq!(live.written(), [wrote(10, 2)]);
    live.at(35);
    assert_eq!(live.written(), [wrote(30, 4)], "of those due at once the newest is enough");
    // An intervention computes what comes next anew, and sends none again.
    live.session.edit_table(ORDERS, TableEdit::Delete(0)).unwrap();
    assert_eq!(live.written(), []);
    live.at(45);
    assert_eq!(live.written(), [wrote(40, 4)]);
}

#[test]
fn going_back_takes_no_file_back_and_writes_it_again_as_time_passes_again() {
    let live = Live::new();
    live.session.start().unwrap();
    live.at(25);
    assert_eq!(live.written(), [wrote(20, 3)]);
    live.session.go_back(secs(12)).unwrap();
    assert_eq!(live.written(), []);
    live.session.step_forward().unwrap();
    assert_eq!(live.written(), [wrote(20, 3)], "stepping passes it too");
    live.session.step_back().unwrap();
    assert_eq!(live.written(), []);
    live.session.start().unwrap();
    live.written();
    live.at(45);
    assert_eq!(live.written().last(), Some(&wrote(30, 4)));
    // Halting shows what was due by then, however soon going back follows.
    live.at(65);
    live.session.halt().unwrap();
    live.session.go_back(secs(12)).unwrap();
    assert_eq!(live.written(), [wrote(50, 6)]);
}

#[test]
fn racing_sends_only_the_newest_of_a_file_when_it_ends() {
    let live = Live::new();
    live.session.set_animation(false).unwrap();
    live.session.go_to(secs(95)).unwrap();
    assert_eq!(live.written(), [wrote(90, 10)]);
    // Animated again from there, and raced again with some of it waiting.
    live.session.set_animation(true).unwrap();
    live.session.start().unwrap();
    live.at(7);
    assert_eq!(live.written(), [wrote(100, 11)]);
    live.session.go_to(secs(3_000)).unwrap();
    live.session.set_animation(false).unwrap();
    assert_eq!(live.written(), [wrote(3_000, 301)]);
    // Going back in the middle of a race, whose newest is written first: it was shown.
    live.session.start().unwrap();
    live.session.go_back(secs(45)).unwrap();
    let written = live.written();
    assert!(written.len() <= 1 && written.iter().all(|(time, _, orders)| *orders as u64 == time / 10 + 1), "{written:?}");
    live.session.go_to(secs(55)).unwrap();
    assert_eq!(live.written(), [wrote(50, 6)]);
    // An intervention in a race sends none twice, nor loses one.
    live.session.go_to(secs(2_000)).unwrap();
    live.session.edit_table(SPARE, TableEdit::RowLimit(7)).unwrap();
    let written = live.written();
    assert_eq!(written.last(), Some(&wrote(2_000, 201)));
    assert!(written.is_sorted_by(|a, b| a.0 < b.0), "{written:?}");
}

#[test]
fn a_race_to_a_time_the_run_is_past_sends_what_was_written_by_then() {
    let live = Live::new();
    live.session.start().unwrap();
    live.at(25);
    assert_eq!(live.written(), [wrote(20, 3)]);
    live.session.halt().unwrap();
    live.session.set_animation(false).unwrap();
    live.session.go_to(secs(55)).unwrap();
    assert_eq!(live.written(), [wrote(50, 6)], "none of what the run wrote after that");
    live.session.go_to(secs(95)).unwrap();
    assert_eq!(live.written(), [wrote(90, 10)]);
}

#[test]
fn reset_writes_what_the_code_leaves_at_shown_time() {
    let live = Live::new();
    live.session.start().unwrap();
    live.at(25);
    live.written();
    live.session.reset().unwrap();
    assert_eq!(live.written(), [(25, "left.csv".into(), 3)], "not what the run ahead of it had by then");
    live.session.start().unwrap();
    live.at(36);
    assert_eq!(live.written(), [wrote(10, 2)], "after Reset its writes are new ones");
    // On the way back.
    live.at(75);
    live.written();
    live.session.go_back(secs(32)).unwrap();
    live.session.reset().unwrap();
    assert_eq!(live.written(), [(32, "left.csv".into(), 4)]);
    live.session.start().unwrap();
    live.at(85);
    assert_eq!(live.written(), [wrote(10, 2)]);
}
