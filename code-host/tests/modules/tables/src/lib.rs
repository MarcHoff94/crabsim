//! Hooks that read and change tables (ADR 0044), for the tests in `tests/tables.rs`, which run them
//! as WebAssembly and natively, and for `benches/tables.rs`.

use crabsim_guest::*;
use std::hint::black_box;

hook! {
    /// Logs a table of cycle times, by class down and Station across, read in every way.
    fn reads(call: Call, times: Object) {
        let (this, mu) = (call.this(), call.mu().expect("an MU came in"));
        let table = times.table().expect("it is one");
        log!("{:?} {} rows, {} columns, {:?}", times.kind(), table.rows(), table.columns(), this.table());
        let class = Class::of_mu(mu).expect("it has one");
        log!("{} {:?} {:?}", class.name(), table.row(mu), table.column(this));
        log!("{:?} {:?} {:?}", table.get::<Time>(this, mu), table.get::<Time>("Fork", class), table.get::<Time>(Column(1), Row(0)));
        log!("{:?} {:?}", table.get::<Time>(this, "Lid"), table.get::<Time>(this, Class::named("MU").expect("it is there")));
        // An object's id is no class's, and a number none either.
        log!("{:?} {:?} {:?}", table.row(Object(1)), table.row(1i64), table.column("Nothing"));
        log!("{:?}", table.read_column::<Time>(this));
        log!("{:?}", table.read_row::<Float>("Body"));
        log!("{:?} {:?}", table.read_column::<Time>("Nothing"), table.read_row::<Time>(Row(9)));
        log!("{:?}", Table::named("Fork"));
    }

    /// Works through a table of orders, by number down: takes the first and appends one, and logs
    /// what is refused.
    fn orders(_call: Call, orders: Object) -> Result<(), Refusal> {
        let table = orders.table().expect("it is one");
        let last = table.get::<Int>("Order", Row(table.rows() as u32 - 1)).expect("each has a number");
        table.append([(last + 1).into(), Cell::EMPTY, "new".into()])?;
        table.set("Pieces", last + 1, 7i64)?;
        log!("{:?} of {:?}", table.get::<Int>("Pieces", last + 1), table.get::<String>("Kind", last + 1));
        table.delete(Row(0))?;
        log!("{:?} {:?}", table.read_column::<Int>("Order"), table.row(last));
        for refused in [
            table.set("Order", Row(0), last + 1),
            table.set("Pieces", Row(0), 1.5),
            table.set("Nothing", Row(0), 1i64),
            table.set("Pieces", 999i64, 1i64),
            table.append([1i64.into()]),
            table.delete(Row(99)),
        ] {
            log!("{}", refused.expect_err("it is refused"));
        }
        Ok(())
    }

    /// Puts a table back.
    fn restore(_call: Call, orders: Object) -> Result<(), Refusal> {
        orders.table().expect("it is one").restore()
    }

    /// Reads and changes the table in the object's own attribute `times`.
    fn own(call: Call) -> Result<(), Refusal> {
        let table = call.this().value::<Table>("times").expect("it has one");
        log!("{:?} {:?}", table.get::<Time>("Time", "red"), table.get::<Time>("Time", "no such colour"));
        table.set("Time", "red", Time::from_secs(9))
    }

    /// A process time from the table: this Station across, the MU's class down, or the Station's own
    /// where the table has none.
    fn time(call: Call, times: Object) -> Time {
        let table = times.table().expect("it is one");
        let own = || call.this().process_time().unwrap_or_default();
        table.get(call.this(), call.mu().expect("an MU came in")).unwrap_or_else(own)
    }

    /// Looks a cell up `count` times, its row found by one of the table's `rows` entries after the
    /// other in the way `how` names.
    fn look(call: Call, table: Object, how: String, count: Int) {
        let table = table.table().expect("it is one");
        let (rows, count) = (table.rows() as i64, count.max(0));
        let column = Column(1);
        // An odd step visits rows all over the table.
        let entries = (0..count).map(|n| n * 7919 % rows);
        let read = |row: Option<Row>| table.get::<Float>(column, row.expect("it has one")).unwrap_or_default();
        let sum: Float = match how.as_str() {
            "nothing" => entries.map(|entry| black_box(entry) as Float).sum(),
            "place" => entries.map(|entry| read(Some(Row(entry as u32)))).sum(),
            "object" => entries.map(|entry| read(table.row(Object(entry as u32)))).sum(),
            "class" => entries.map(|entry| read(table.row(Class(entry as u32)))).sum(),
            "mu" => {
                let mu = call.mu().expect("an MU came in");
                (0..count).map(|_| read(table.row(black_box(mu)))).sum()
            }
            "number" => entries.map(|entry| read(table.row(entry))).sum(),
            "name" => {
                let name = String::from("entry 5");
                (0..count).map(|_| read(table.row(black_box(&name)))).sum()
            }
            "column" => (0..count).map(|_| table.read_column::<Float>(column).into_iter().flatten().sum::<Float>()).sum(),
            _ => panic!("no way called {how}"),
        };
        log!("{sum}");
    }
}
