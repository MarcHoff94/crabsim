//! Order lists (ADR 0044, spec issue 403 T13) at the run's interface: a Source working off its
//! rows in order, from their starts, over and over, and going on as code or a user changes them.

use std::sync::Arc;

use crabsim::attributes::{AttributeId, SourceValue};
use crabsim::flows::MuKindId;
use crabsim::search::{ColumnBy, SortBy};
use crabsim::tables::{Column, Contents, Shape, EMPTY};
use crabsim::{
    CallKind, ClassTree, Decision, EventType, Hook, HookCall, HookError, HookRun, Hooks, Lifecycle, LiveSession, ModelDescription, MuKind, ObjectHooks, ObjectKind, OccurrenceKind, OrderWait, ProcessState,
    Recording, RunState, SessionOutput, SessionSettings, SetTo, SimTime, SimulationRun, SourceOrders, TableDescription, TableEdit, TableError, TableId, Type,
};

fn secs(secs: u64) -> SimTime {
    SimTime::from_secs(secs)
}

/// A time as a cell holds it.
fn ms(secs: u64) -> f64 {
    secs as f64 * 1_000.0
}

// The classes: MU, of it Body, Lid and Spare, which no MU kind is of.
const BODY: f64 = 1.0;
const LID: f64 = 2.0;
const SPARE: f64 = 3.0;

const WEIGHT: AttributeId = 0;
const NUMBER: AttributeId = 1;

const PRODUCT: u32 = 0;
const COUNT: u32 = 1;
const START: u32 = 2;
const WEIGHTS: u32 = 3;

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

/// A Source with an MU every 10 s and a Drain. A body weighs 1 and has a number, a lid has neither.
struct Shop {
    model: ModelDescription,
    source: u32,
    drain: u32,
    table: TableId,
    body: MuKindId,
    lid: MuKindId,
}

/// The rows of an order list: product, count, start in seconds, and weight.
type Row = (f64, f64, Option<u64>, f64);

fn row((product, count, start, weight): Row) -> [f64; 4] {
    [product, count, start.map_or(EMPTY, ms), weight]
}

fn shop(rows: &[Row], repeat: bool) -> Shop {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let drain = model.add_drain();
    model.connect(source, drain);
    let body = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    let lid = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.declare_attribute(body, WEIGHT, 1.0);
    model.declare_attribute(body, NUMBER, 0.0);
    model.set_source_values(source, vec![(NUMBER, SourceValue::Sequence), (WEIGHT, SourceValue::Value(2.0))]);
    let classes = Arc::new(ClassTree {
        names: ["MU", "Body", "Lid", "Spare"].map(String::from).to_vec(),
        parents: vec![None, Some(0), Some(0), Some(0)],
        mu_kinds: vec![0, 1, 2],
        objects: Vec::new(),
    });
    model.set_classes(classes.clone());
    let columns = vec![Column::named("Product", Type::Class(None)), Column::named("Count", Type::Int), Column::named("Start", Type::Time), Column::named("weight", Type::Float)];
    let cells: Vec<f64> = rows.iter().copied().flat_map(row).collect();
    let rows = Contents::new(Shape::new(columns, None, classes).unwrap(), &cells).unwrap();
    let (_, table) = model.add_table(TableDescription::new("Orders", rows));
    model.set_source_orders(source, Some(SourceOrders { table, product: PRODUCT, count: COUNT, start: Some(START), values: vec![(WEIGHTS, WEIGHT)], repeat }));
    Shop { model, source, drain, table, body, lid }
}

impl Shop {
    /// Calls `script` at each MU that comes into the Drain.
    fn at_the_drain(&mut self, script: impl Fn(&mut HookRun<'_>) + Send + Sync + 'static) {
        self.model.set_hooks(Box::new(Code(Arc::new(move |_, run| {
            script(run);
            Ok(None)
        }))));
        self.model.set_object_hooks(self.drain, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    }

    fn run(&self) -> SimulationRun {
        let mut run = self.model.build(0);
        run.set_recording(Recording::ALL);
        run
    }

    /// When a Source made an MU, in seconds, and of which class.
    fn made(&self, occurrences: Vec<crabsim::Occurrence>) -> Vec<(u64, f64)> {
        let class = |kind: MuKindId| if kind == self.body { BODY } else if kind == self.lid { LID } else { 0.0 };
        occurrences
            .into_iter()
            .filter_map(|occurrence| match occurrence.kind {
                OccurrenceKind::MuCreated { kind, .. } => Some((occurrence.time.as_secs(), class(kind))),
                _ => None,
            })
            .collect()
    }

    /// The same from Init to `until`.
    fn made_by(&self, run: &mut SimulationRun, until: u64) -> Vec<(u64, f64)> {
        let mut occurrences = run.init().unwrap();
        occurrences.extend(run.advance_to(secs(until)).unwrap());
        self.made(occurrences)
    }

    fn made_until(&self, run: &mut SimulationRun, until: u64) -> Vec<(u64, f64)> {
        self.made(run.advance_to(secs(until)).unwrap())
    }
}

fn waiting(run: &SimulationRun) -> Option<OrderWait> {
    run.state().orders[0].waiting
}

/// Sets a cell by hand.
fn set(column: u32, row: u32, to: f64) -> TableEdit {
    TableEdit::SetCell { column, row, to: SetTo::Number(to) }
}

fn append(new: Row) -> TableEdit {
    TableEdit::Append(row(new).map(SetTo::Number).to_vec())
}

#[test]
fn orders_are_worked_off_in_order_each_from_its_start_or_as_the_one_before_is_done() {
    // The third's start is past by the time the second is done; the last makes nothing.
    let shop = shop(&[(BODY, 2.0, None, EMPTY), (LID, 1.0, Some(50), EMPTY), (BODY, 2.0, Some(5), EMPTY), (LID, -1.0, Some(500), EMPTY)], false);
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 45), [(0, BODY), (10, BODY)]);
    let state = run.state();
    assert_eq!(state.objects[shop.source as usize].process, ProcessState::Idle);
    let progress = &state.orders[0];
    assert_eq!((progress.source, progress.table, progress.row, progress.made, progress.count, progress.waiting), (shop.source, shop.table, Some(1), 0, Some(1.0), Some(OrderWait::Start(secs(50)))));
    assert_eq!(shop.made_until(&mut run, 1_000), [(50, LID), (60, BODY), (70, BODY)]);
    let state = run.state();
    assert_eq!((state.orders[0].row, state.orders[0].waiting), (Some(3), Some(OrderWait::Order)));
    let source = &state.objects[shop.source as usize];
    assert_eq!((source.process.clone(), source.made, source.contents.len()), (ProcessState::Idle, None, 0));
    assert_eq!(state.objects[shop.drain as usize].statistics.mus_in, 5);
    assert_eq!(source.statistics.time_idle, secs(30 + 920), "from 20 s to 50 s, and from 80 s on");
    assert_eq!(run.next_event_time(), None, "it is Idle for good");
}

#[test]
fn a_source_without_orders_makes_nothing_and_the_run_goes_on() {
    for repeat in [false, true] {
        for rows in [&[][..], &[(BODY, 0.0, None, EMPTY), (LID, 0.0, None, EMPTY)]] {
            let shop = shop(rows, repeat);
            let mut run = shop.run();
            assert_eq!(shop.made_by(&mut run, 100), []);
            assert_eq!(waiting(&run), Some(OrderWait::Order));
        }
    }
}

#[test]
fn an_order_list_repeats_from_the_first_order_once_the_last_is_done() {
    let shop = shop(&[(LID, 0.0, None, EMPTY), (BODY, 1.0, Some(15), EMPTY), (LID, 2.0, None, EMPTY)], true);
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 74), [(15, BODY), (25, LID), (35, LID), (45, BODY), (55, LID), (65, LID)]);
}

#[test]
fn a_column_gives_the_orders_mus_their_attribute_and_an_empty_cell_leaves_it() {
    let shop = shop(&[(BODY, 1.0, None, 7.5), (BODY, 1.0, None, EMPTY), (LID, 1.0, None, 3.0)], false);
    let mut run = shop.run();
    run.init().unwrap();
    let values = |run: &SimulationRun| run.state().attributes.first().map(|mu| mu.values.clone());
    assert_eq!(values(&run), Some(vec![(WEIGHT, 7.5), (NUMBER, 1.0)]));
    run.advance_to(secs(10)).unwrap();
    assert_eq!(values(&run), Some(vec![(WEIGHT, 2.0), (NUMBER, 2.0)]), "the Source's own value");
    run.advance_to(secs(20)).unwrap();
    assert_eq!(values(&run), None, "a lid has no weight");
}

#[test]
fn a_waiting_source_goes_on_with_the_orders_code_adds() {
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY)], false);
    let table = shop.table;
    // Three orders in all, each asked for as the MU before is delivered, the last 20 s later.
    shop.at_the_drain(move |run| {
        let rows = run.table(table).unwrap().rows();
        if rows < 3 {
            run.append_row(table, &row((LID, 1.0, (rows == 2).then_some(40), EMPTY))).unwrap();
        }
    });
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 200), [(0, BODY), (10, LID), (40, LID)]);
    // Reset takes code's orders back and begins with the first again.
    run.reset();
    assert_eq!((run.state().orders[0].row, run.state().orders[0].made, waiting(&run)), (Some(0), 0, None));
    assert_eq!(shop.made_by(&mut run, 200), [(0, BODY), (10, LID), (40, LID)]);
}

#[test]
fn a_list_used_as_a_queue_stays_short_and_no_order_is_skipped() {
    // Code asks for the next order and deletes the one just delivered, however far on the Source is.
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY), (LID, 1.0, None, EMPTY)], false);
    let table = shop.table;
    shop.at_the_drain(move |run| {
        let product = run.table(table).unwrap().cell(PRODUCT, 0).unwrap();
        run.append_row(table, &row((product, 1.0, None, EMPTY))).unwrap();
        run.delete_row(table, 0).unwrap();
    });
    let mut run = shop.run();
    let made = shop.made_by(&mut run, 10_000);
    assert_eq!(made.len(), 1_001);
    assert!(made.iter().enumerate().all(|(at, &made)| made == (at as u64 * 10, if at % 2 == 0 { BODY } else { LID })));
    assert_eq!(run.state().tables[0].rows.rows(), 2);
}

/// Calls `script` once, as the MU made at 20 s comes into the Drain, and says when the Source made
/// which MU from that one on.
fn made_after(rows: &[Row], script: impl Fn(&mut HookRun<'_>, TableId, u32) + Send + Sync + 'static) -> Vec<(u64, f64)> {
    let mut shop = shop(rows, false);
    let (table, source) = (shop.table, shop.source);
    shop.at_the_drain(move |run| {
        if run.time() == secs(20) {
            script(run, table, source);
        }
    });
    let mut run = shop.run();
    shop.made_by(&mut run, 1_000).split_off(2)
}

/// Two of the second order's three are made as code changes the rows.
const MIDWAY: [Row; 3] = [(LID, 1.0, None, EMPTY), (BODY, 3.0, None, EMPTY), (LID, 1.0, None, EMPTY)];

#[test]
fn a_source_keeps_its_order_wherever_it_moves_to() {
    let rest = [(20, BODY), (30, BODY), (40, LID)];
    let lids = |count| (0..count).flat_map(|_| row((LID, 1.0, None, EMPTY))).collect::<Vec<f64>>();
    // Before it, even at its place, nothing of them is made; after it they are.
    for before in [0, 1] {
        let made = made_after(&MIDWAY, move |run, table, source| {
            assert_eq!(run.current_order(source), Some(1));
            run.insert_rows(table, Some(before), 4, &lids(5)).unwrap();
            assert_eq!(run.current_order(source), Some(6));
        });
        assert_eq!(made, rest, "before row {before}");
    }
    let made = made_after(&MIDWAY, move |run, table, source| {
        run.insert_rows(table, Some(2), 4, &lids(1)).unwrap();
        run.insert_rows(table, None, 4, &lids(1)).unwrap();
        assert_eq!(run.current_order(source), Some(1));
    });
    assert_eq!(made, [(20, BODY), (30, BODY), (40, LID), (50, LID), (60, LID)]);
    // Sorted by count, falling, its order comes first and both others after it.
    let made = made_after(&MIDWAY, |run, table, source| {
        run.sort_table(table, &[SortBy { column: ColumnBy::Name("Count"), descending: true }], &|_| None).unwrap();
        assert_eq!(run.current_order(source), Some(0));
    });
    assert_eq!(made, [(20, BODY), (30, BODY), (40, LID), (50, LID)]);
    // Sorted the other way it is the last.
    let made = made_after(&MIDWAY, |run, table, source| {
        run.sort_table(table, &[SortBy { column: ColumnBy::Place(COUNT), descending: false }], &|_| None).unwrap();
        assert_eq!(run.current_order(source), Some(2));
    });
    assert_eq!(made, [(20, BODY), (30, BODY)]);
}

#[test]
fn deleting_many_orders_at_once_leaves_a_source_at_its_own_or_at_the_next() {
    let cases: [(&[u32], Option<u32>, &[(u64, f64)]); 5] = [
        (&[0], Some(0), &[(20, BODY), (30, BODY), (40, LID)]),
        (&[0, 2], Some(0), &[(20, BODY), (30, BODY)]),
        // Its last MU isn't made.
        (&[0, 1], Some(0), &[(20, BODY), (30, LID)]),
        // Past them all it is at the row the next one appended gets.
        (&[1, 2], Some(1), &[(20, BODY)]),
        (&[0, 1, 2], Some(0), &[(20, BODY)]),
    ];
    for (rows, at, then) in cases {
        let made = made_after(&MIDWAY, move |run, table, source| {
            run.delete_rows(table, rows.to_vec()).unwrap();
            assert_eq!(run.current_order(source), at, "{rows:?}");
        });
        assert_eq!(made, then, "{rows:?}");
    }
    let made = made_after(&MIDWAY, |run, table, source| {
        assert_eq!(run.take_row(table, false).unwrap().map(|taken| taken[..2].to_vec()), Some(vec![LID, 1.0]));
        assert_eq!(run.current_order(source), Some(0));
        run.take_row(table, true).unwrap();
        run.take_row(table, true).unwrap();
        assert_eq!((run.current_order(source), run.take_row(table, true)), (Some(0), Ok(None)));
        run.insert_rows(table, Some(0), 4, &row((LID, 2.0, None, EMPTY))).unwrap();
        assert_eq!(run.current_order(source), Some(0));
    });
    assert_eq!(made, [(20, BODY), (30, LID), (40, LID)]);
}

#[test]
fn code_that_deletes_the_orders_done_runs_past_the_row_limit() {
    // Ten orders more whenever fewer than five are left, in a list of at most 20 rows.
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY)], false);
    let (table, source) = (shop.table, shop.source);
    let mut contents = Arc::unwrap_or_clone(shop.model.tables()[table as usize].rows.clone());
    contents = Contents::new(contents.shape().clone(), &row((BODY, 1.0, None, EMPTY))).unwrap();
    shop.model.set_table(table, TableDescription { row_limit: 20, ..TableDescription::new("Orders", contents) });
    shop.at_the_drain(move |run| {
        let rows = run.table(table).unwrap().rows();
        let at = run.current_order(source).unwrap();
        if rows - at < 5 {
            run.delete_rows(table, (0..at).collect()).unwrap();
            let more: Vec<f64> = (0..10).flat_map(|at| row((if at % 2 == 0 { LID } else { BODY }, 1.0, None, EMPTY))).collect();
            run.insert_rows(table, None, 4, &more).unwrap();
        }
    });
    let mut run = shop.run();
    let made = shop.made_by(&mut run, 10_000);
    assert_eq!(made.len(), 1_001);
    assert!(made.iter().enumerate().skip(1).all(|(at, &made)| made == (at as u64 * 10, if at % 2 == 1 { LID } else { BODY })));
}

#[test]
fn sources_with_one_order_list_keep_an_order_each_and_others_have_none() {
    // The second Source works through the list at half the pace of the first.
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY), (LID, 1.0, None, EMPTY), (BODY, 1.0, None, EMPTY), (LID, 1.0, None, EMPTY), (BODY, 1.0, None, EMPTY)], false);
    let (table, source, drain) = (shop.table, shop.source, shop.drain);
    let slow = shop.model.add_source(secs(20));
    let end = shop.model.add_drain();
    shop.model.connect(slow, end);
    shop.model.set_source_orders(slow, Some(SourceOrders { table, product: PRODUCT, count: COUNT, start: None, values: Vec::new(), repeat: false }));
    shop.at_the_drain(move |run| {
        let at = |run: &HookRun<'_>| [source, slow, drain].map(|object| run.current_order(object));
        if run.time() == secs(30) {
            assert_eq!(at(run), [Some(3), Some(1), None]);
            run.delete_rows(table, vec![0]).unwrap();
            assert_eq!(at(run), [Some(2), Some(0), None]);
            run.clear_table(table).unwrap();
            assert_eq!(at(run), [Some(0), Some(0), None]);
        }
    });
    let mut run = shop.run();
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    assert_eq!(run.state().objects[drain as usize].statistics.mus_in, 4);
}

#[test]
fn deleting_the_order_it_is_at_ends_it_and_one_before_or_after_doesnt() {
    let rows = [(LID, 0.0, None, EMPTY), (BODY, 5.0, None, EMPTY), (LID, 1.0, None, EMPTY), (BODY, 1.0, None, EMPTY)];
    for (row, then) in [(0, [(20, BODY), (30, BODY), (40, BODY), (50, LID), (60, BODY)].as_slice()), (1, &[(20, LID), (30, BODY)]), (2, &[(20, BODY), (30, BODY), (40, BODY), (50, BODY)])] {
        let shop = shop(&rows, false);
        let mut run = shop.run();
        assert_eq!(shop.made_by(&mut run, 15), [(0, BODY), (10, BODY)]);
        run.edit_table(shop.table, &TableEdit::Delete(row)).unwrap();
        assert_eq!(shop.made_until(&mut run, 1_000), then, "deleting row {row}");
    }
    // The last of all: the next one appended follows.
    let shop = shop(&rows[1..2], false);
    let mut run = shop.run();
    shop.made_by(&mut run, 15);
    run.edit_table(shop.table, &TableEdit::Delete(0)).unwrap();
    assert_eq!(run.state().orders[0].row, None);
    assert_eq!(shop.made_until(&mut run, 100), []);
    run.edit_table(shop.table, &append((LID, 1.0, None, EMPTY))).unwrap();
    assert_eq!(shop.made_until(&mut run, 200), [(100, LID)]);
}

#[test]
fn a_change_by_hand_holds_from_the_next_mu_on() {
    let shop = shop(&[(BODY, 2.0, None, EMPTY), (LID, 1.0, Some(500), EMPTY)], false);
    let mut run = shop.run();
    shop.made_by(&mut run, 5);
    run.edit_table(shop.table, &set(PRODUCT, 0, LID)).unwrap();
    run.edit_table(shop.table, &set(COUNT, 0, 3.0)).unwrap();
    assert_eq!(shop.made_until(&mut run, 100), [(10, LID), (20, LID)]);
    // While it waits for a start: later, then earlier, than the event queued for the first.
    run.edit_table(shop.table, &set(START, 1, ms(700))).unwrap();
    assert_eq!(shop.made_until(&mut run, 600), []);
    assert_eq!(waiting(&run), Some(OrderWait::Start(secs(700))));
    run.edit_table(shop.table, &set(START, 1, ms(650))).unwrap();
    assert_eq!(shop.made_until(&mut run, 800), [(650, LID)]);
    // It is done, and still the order it is at.
    run.edit_table(shop.table, &set(COUNT, 1, 2.0)).unwrap();
    assert_eq!(shop.made_until(&mut run, 900), [(800, LID)]);
    // Every row anew: it goes on at the same number, and waits beyond the last.
    let rows = |rows: &[Row]| TableEdit::Rows(Arc::new(rows.iter().copied().flat_map(row).map(SetTo::Number).collect()));
    run.edit_table(shop.table, &rows(&[(BODY, 9.0, None, EMPTY), (BODY, 3.0, None, EMPTY)])).unwrap();
    assert_eq!(shop.made_until(&mut run, 1_000), [(900, BODY)]);
    run.edit_table(shop.table, &rows(&[(BODY, 9.0, None, EMPTY)])).unwrap();
    assert_eq!(shop.made_until(&mut run, 1_100), []);
    run.edit_table(shop.table, &append((LID, 1.0, None, EMPTY))).unwrap();
    assert_eq!(shop.made_until(&mut run, 1_200), [(1_100, LID)]);
}

#[test]
fn an_order_half_typed_waits_until_it_is_whole() {
    let shop = shop(&[], false);
    let mut run = shop.run();
    shop.made_by(&mut run, 5);
    run.edit_table(shop.table, &append((LID, EMPTY, None, EMPTY))).unwrap();
    run.edit_table(shop.table, &append((BODY, 1.0, None, EMPTY))).unwrap();
    assert_eq!(shop.made_until(&mut run, 20), []);
    assert_eq!(waiting(&run), Some(OrderWait::Incomplete));
    run.edit_table(shop.table, &set(COUNT, 0, 1.0)).unwrap();
    assert_eq!(shop.made_until(&mut run, 50), [(20, LID), (30, BODY)]);
}

#[test]
fn an_order_no_source_could_work_off_is_refused() {
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY)], false);
    let table = shop.table;
    shop.at_the_drain(move |run| {
        let refused = |done: Result<(), TableError>| done.unwrap_err().reason;
        assert_eq!(refused(run.append_row(table, &row((EMPTY, 1.0, None, EMPTY)))), "table \"Orders\": an order needs its product");
        assert_eq!(refused(run.append_row(table, &row((LID, EMPTY, None, EMPTY)))), "table \"Orders\": an order needs its count");
        assert_eq!(refused(run.set_cell(table, COUNT, 0, EMPTY)), "table \"Orders\": an order needs its count");
        assert_eq!(refused(run.set_cell(table, PRODUCT, 0, SPARE)), "table \"Orders\": the model has no MUs of class \"Spare\" a Source could make");
        run.set_cell(table, START, 0, EMPTY).unwrap();
    });
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 100), [(0, BODY)]);
    assert!(run.edit_table(table, &set(PRODUCT, 0, SPARE)).unwrap_err().to_string().contains("no MUs of class \"Spare\""));
}

#[test]
#[should_panic(expected = "has no column #3 that holds a count")]
fn an_order_list_without_the_columns_its_source_reads_makes_no_run() {
    let mut shop = shop(&[], false);
    shop.model.set_source_orders(shop.source, Some(SourceOrders { table: shop.table, product: PRODUCT, count: START, start: None, values: Vec::new(), repeat: false }));
    shop.model.build(0);
}

#[test]
fn a_start_that_comes_while_the_source_is_paused_waits_for_its_end() {
    let shop = shop(&[(BODY, 1.0, Some(20), EMPTY), (LID, 1.0, None, EMPTY), (LID, 1.0, Some(100), EMPTY)], false);
    let mut run = shop.run();
    let mut occurrences = run.init().unwrap();
    // Over the first start, in the first interval and while it waits for the third.
    for (from, to) in [(10, 30), (35, 38), (60, 70)] {
        run.schedule_event(secs(from), EventType::PauseOn, shop.source).unwrap();
        run.schedule_event(secs(to), EventType::PauseOff, shop.source).unwrap();
    }
    occurrences.extend(run.advance_to(secs(1_000)).unwrap());
    assert_eq!(shop.made(occurrences), [(30, BODY), (43, LID), (100, LID)]);
}

#[test]
fn a_blocked_source_begins_the_next_order_once_its_mu_has_gone() {
    let mut model = shop(&[(BODY, 2.0, None, EMPTY), (LID, 1.0, None, EMPTY)], false);
    let slow = model.model.add_station(secs(25), crabsim::FailureProfile::new(1.0, crabsim::random_numbers::Distribution::CONSTANT { value: 0.0 }, 0));
    let end = model.model.add_drain();
    // Turn about to the Station and the Drain, so it is the Station alone from the second MU on.
    model.model.connect(slow, end);
    let source = model.model.add_source(secs(10));
    model.model.connect(source, slow);
    let orders = model.model.source_orders(model.source).cloned();
    model.model.set_source_orders(model.source, None);
    model.model.set_source_limit(model.source, Some(0));
    model.model.set_source_orders(source, orders);
    let mut run = model.run();
    assert_eq!(model.made_by(&mut run, 1_000), [(0, BODY), (10, BODY), (35, LID)]);
    let state = run.state();
    assert_eq!((state.objects[source as usize].process.clone(), state.objects[end as usize].statistics.mus_in), (ProcessState::Idle, 3));
    assert_eq!(state.objects[source as usize].statistics.time_blocked, secs(15 + 15));
}

#[test]
fn an_mu_code_takes_out_in_its_interval_leaves_the_interval_as_it_is() {
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY)], false);
    let (table, drain) = (shop.table, shop.drain);
    // As the MU is made it goes to the Drain at once, and code adds orders: the next still comes only
    // as the interval ends.
    shop.model.set_hooks(Box::new(Code(Arc::new(move |call: &HookCall, run: &mut HookRun<'_>| {
        if let CallKind::Entry { mu, .. } = &call.kind {
            run.move_mu(mu.id, drain).unwrap();
            if run.table(table).unwrap().rows() < 3 {
                run.append_row(table, &row((LID, 1.0, None, EMPTY))).unwrap();
            }
        }
        Ok(None)
    }))));
    shop.model.set_object_hooks(shop.source, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 100), [(0, BODY), (10, LID), (20, LID)]);
}

#[test]
fn changes_while_a_source_waits_for_a_start_leave_no_events_behind() {
    let mut shop = shop(&[(BODY, 1.0, Some(9_000), EMPTY)], false);
    let table = shop.table;
    let other = shop.model.add_source(secs(1));
    let sink = shop.model.add_drain();
    shop.model.connect(other, sink);
    // Another Source's MU sets a cell of the list every second.
    shop.model.set_hooks(Box::new(Code(Arc::new(move |_: &HookCall, run: &mut HookRun<'_>| {
        for _ in 0..5 {
            run.set_cell(table, WEIGHTS, 0, 1.0).unwrap();
        }
        Ok(None)
    }))));
    shop.model.set_object_hooks(sink, ObjectHooks { on_entry: Some(Hook::new(0)), ..ObjectHooks::default() });
    let mut run = shop.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(5_000)).unwrap();
    // One exit of the other Source a second, and one look at the list.
    assert!(run.events_processed() <= 2 * 5_000 + 10, "{}", run.events_processed());
    run.advance_to(secs(9_500)).unwrap();
    assert_eq!(run.state().objects[shop.drain as usize].statistics.mus_in, 1);
}

#[test]
fn sources_with_one_order_list_each_work_off_all_of_it() {
    let mut shop = shop(&[(BODY, 1.0, None, EMPTY), (LID, 2.0, None, EMPTY)], false);
    let second = shop.model.add_source(secs(5));
    shop.model.connect(second, shop.drain);
    let orders = shop.model.source_orders(shop.source).cloned();
    shop.model.set_source_orders(second, orders);
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 100), [(0, BODY), (0, BODY), (5, LID), (10, LID), (10, LID), (20, LID)]);
}

#[test]
fn a_checkpoint_goes_on_with_the_orders_as_the_run_does() {
    let mut shop = shop(&[(BODY, 3.0, None, EMPTY), (LID, 2.0, Some(100), EMPTY)], true);
    let table = shop.table;
    shop.at_the_drain(move |run| {
        if run.table(table).unwrap().rows() < 6 {
            run.append_row(table, &row((LID, 1.0, None, EMPTY))).unwrap();
        }
    });
    for at in [0, 15, 30, 50, 105, 400] {
        let mut run = shop.model.build(0);
        run.init().unwrap();
        run.advance_to(secs(at)).unwrap();
        let mut checkpoint = run.clone();
        run.advance_to(secs(2_000)).unwrap();
        checkpoint.advance_to(secs(2_000)).unwrap();
        assert_eq!(checkpoint.state(), run.state());
    }
}

#[test]
fn hooks_before_init_and_after_reset_may_write_the_orders() {
    let mut shop = shop(&[], false);
    let table = shop.table;
    shop.model.set_hooks(Box::new(Code(Arc::new(move |_: &HookCall, run: &mut HookRun<'_>| {
        run.append_row(table, &row((LID, 1.0, None, EMPTY))).unwrap();
        Ok(None)
    }))));
    shop.model.set_lifecycle_hook(Lifecycle::BeforeInit, Some(0));
    shop.model.set_lifecycle_hook(Lifecycle::AfterReset, Some(0));
    let mut run = shop.run();
    assert_eq!(shop.made_by(&mut run, 100), [(0, LID)]);
    run.reset();
    assert_eq!(shop.made_by(&mut run, 100), [(0, LID), (10, LID)]);
}

/// A clock that goes on by an hour at each reading, so a session gets where it is told to go.
struct Hurrying(std::sync::atomic::AtomicU64);

impl crabsim::Clock for Hurrying {
    fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.0.fetch_add(3_600, std::sync::atomic::Ordering::Relaxed))
    }
}

/// How many MUs of the Drain's a session has once it is at `at`, and its state then.
fn at(session: &LiveSession, at: u64) -> (u64, RunState) {
    session.go_to(secs(at)).unwrap();
    session.sync().unwrap();
    session.request_state().unwrap();
    session.sync().unwrap();
    let state = session.outputs().try_iter().filter_map(|output| if let SessionOutput::State(state) = output { Some(state) } else { None }).last().expect("asked for");
    assert_eq!(state.time, secs(at));
    let delivered = state.objects.iter().filter(|object| object.kind == ObjectKind::Drain).map(|drain| drain.statistics.mus_in).sum();
    (delivered, state)
}

#[test]
fn a_live_session_goes_on_with_orders_given_by_hand_and_keeps_its_place_going_back() {
    let shop = shop(&[(LID, 1.0, None, EMPTY), (BODY, 3.0, None, EMPTY)], false);
    let model = shop.model.clone();
    let session = LiveSession::with_settings(move || model.build(0), Hurrying(Default::default()), SessionSettings { checkpoint_spacing: 3, ..SessionSettings::default() });
    // One lid and three bodies, the last delivered at 40 s, and one more added at 100 s.
    assert_eq!(at(&session, 100).0, 4);
    session.edit_table(shop.table, append((LID, 1.0, None, EMPTY))).unwrap();
    assert_eq!(at(&session, 200).0, 5);
    // The first, done, is deleted, and going back into the second goes on with that.
    session.edit_table(shop.table, TableEdit::Delete(0)).unwrap();
    let (delivered, state) = at(&session, 25);
    assert_eq!((delivered, state.orders[0].row, state.orders[0].made, state.tables[0].rows.rows()), (2, Some(0), 2, 2));
    assert_eq!(at(&session, 45).0, 4);
    assert_eq!(at(&session, 60).0, 5, "the order added stays, and follows at once");
    session.reset().unwrap();
    session.start().unwrap();
    assert_eq!(at(&session, 200).0, 4, "three bodies and a lid");
}
