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
        Ok(orders.table().expect("it is one").restore()?)
    }

    /// Reads and changes the table in the object's own attribute `times`.
    fn own(call: Call) -> Result<(), Refusal> {
        let table = call.this().value::<Table>("times").expect("it has one");
        log!("{:?} {:?}", table.get::<Time>("Time", "red"), table.get::<Time>("Time", "no such colour"));
        Ok(table.set("Time", "red", Time::from_secs(9))?)
    }

    /// Finds, counts, adds, deletes and sorts orders 1 to 3, each kind of call at least once.
    fn searches(call: Call, orders: Object) -> Result<(), TableError> {
        let table = orders.table().expect("it is one");
        let order = |row: Option<Row>| row.and_then(|row| table.get::<Int>("Order", row));
        let red = || column("Kind").is("red");
        table.append_rows([[4.into(), 5.into(), "red".into()], [5.into(), Cell::EMPTY, "red".into()]])?;
        table.insert_rows(1i64, vec![vec![6.into(), 60.into(), "Red wine".into()]])?;
        log!("{:?}", table.read_column::<Int>("Order"));
        log!("{:?} {:?}", order(table.find(red())?), order(table.find_from(Row(5), red())?));
        log!("{:?} {:?}", order(table.find(red().and(column(Column(1)).is_empty()))?), table.find(red().and(column("Pieces").above(5)))?);
        log!("{:?}", table.find_all(column("Kind").contains("wine").or(column("Pieces").at_most(5)).or(column("Order").is(3)))?);
        log!("{} {} {}", table.count(column("Pieces").at_least(20))?, table.count(column("Pieces").is_not(20))?, table.count(column("Order").is(5))?);
        log!("{:?} {:?}", table.sum::<Int>("Pieces")?, table.mean::<Float>("Pieces")?);
        log!("{:?} {:?} {:?}", table.min::<Int>("Pieces")?, table.max::<Int>(Column(1))?, orders.current_order());
        log!("{:?} {:?}", table.find_from(Row(6), red())?, table.find_from(Row(9), red())?);
        table.sort([ascending("Kind"), descending("Pieces")])?;
        log!("{:?}", table.read_column::<Int>("Order"));
        table.sort("Pieces")?;
        log!("{:?}", table.read_column::<Int>("Pieces"));
        table.delete_rows([5i64, 6])?;
        table.delete_rows(Row(1)..Row(2))?;
        log!("{:?} {:?}", table.read_column::<Int>("Order"), table.row(3i64));
        let (first, last) = (table.take_first()?.expect("it has rows"), table.take_last()?.expect("it has rows"));
        log!("{:?} {:?} {:?} {:?}", first.get::<Int>("Order"), first.get::<String>("Kind"), last.get::<Int>("Order"), last.get::<Int>("Nothing"));
        for refused in [
            table.find(column("Due").below(now())).map(|_| ()),
            table.count(column("Pieces").below(now())).map(|_| ()),
            table.find_from(9i64, red()).map(|_| ()),
            table.find_all(red().and(column("Kind").is_empty()).and(column("Pieces").contains("1"))).map(|_| ()),
            table.append_rows([[7.into(), 1.into(), Cell::EMPTY], [7.into(), 1.into(), Cell::EMPTY]]),
            table.append_rows([vec![7.into()], vec![]]),
            table.delete_rows([Row(0), Row(1)]),
            table.delete_rows(..=Row(1)),
            table.sort("Due"),
            table.sum::<Int>("Kind").map(|_| ()),
            table.copy_rows(Table(99)),
        ] {
            match refused.expect_err("it is refused") {
                TableError::NoSuchColumn(why) => log!("no column: {why}"),
                TableError::NoSuchRow(why) => log!("no row: {why}"),
                TableError::WrongType(why) => log!("type: {why}"),
                TableError::TakenEntry(why) => log!("taken: {why}"),
                other => log!("other: {other}"),
            }
        }
        table.clear()?;
        log!("{} {:?} {:?} {:?}", table.rows(), table.take_last()?, table.sum::<Int>("Pieces")?, table.find(column("Order").is(1))?);
        call.this().value::<Int>("nothing").map_or(Ok(()), |_| Err(Refusal("it has no such attribute".into())))?;
        Ok(())
    }

    /// Deletes the orders that `source` has done and asks for one more of the last one's product.
    fn next_order(_call: Call, source: Object, orders: Object) -> Result<(), TableError> {
        let table = orders.table().expect("it is one");
        let at = source.current_order().expect("it has orders");
        table.delete_rows(..at)?;
        let sedan = Class::named("Sedan").expect("it is there");
        table.append([sedan.into(), 1.into()])?;
        log!("{at:?} {:?} {:?} {}", source.current_order(), orders.current_order(), table.count(column("Product").is(sedan))?);
        Ok(())
    }

    /// The same on a list of times in the object's own attribute `times`.
    fn list(call: Call) -> Result<(), TableError> {
        let list = call.this().value::<List>("times").expect("it has one");
        list.append(Time::from_secs(9))?;
        list.append_rows([Time::from_secs(5), Time::from_secs(7)])?;
        list.insert_rows(Row(0), [Time::from_secs(6)])?;
        log!("{:?} {} {}", list.read::<Time>(), list.len(), list.is_empty());
        log!("{:?} {:?}", list.find(value().above(Time::from_secs(6)))?, list.find_all(value().at_most(Time::from_secs(6)))?);
        log!("{} {:?} {:?}", list.count(value().is_empty())?, list.sum::<Time>()?, list.mean::<Time>()?);
        list.sort_descending()?;
        list.set(Row(3), Time::from_secs(1))?;
        list.delete_rows([Row(0)])?;
        log!("{:?} {:?} {:?}", list.read::<Time>(), list.min::<Time>()?, list.max::<Time>()?);
        list.sort()?;
        log!("{:?} {:?} {:?}", list.take_first::<Time>()?, list.take_last::<Time>()?, list.get::<Time>(Row(0)));
        list.clear()?;
        log!("{:?} {}", list.take_first::<Time>()?, list.table().rows());
        log!("{}", list.append(Time::from_secs(-1)).expect_err("a time is never below 0"));
        Ok(())
    }

    /// Reads the orders of a file, writes them into another and into the one the table remembers, and
    /// logs what is refused.
    fn files(_call: Call, orders: Object) -> Result<(), TableError> {
        let table = orders.table().expect("it is one");
        table.read_csv("orders.csv")?;
        log!("{:?}", table.read_column::<Int>("Order"));
        table.append([9i64.into(), Cell::EMPTY, "new".into()])?;
        let file = format!("left-{}.csv", table.rows());
        table.write_csv(&*file)?;
        table.write_csv(None)?;
        table.clear()?;
        table.read_csv(None)?;
        log!("{:?}", table.read_column::<Int>("Order"));
        for refused in [table.read_csv("none.csv"), table.read_csv("bad.csv"), table.write_csv("../orders.csv")] {
            match refused {
                Err(TableError::NoSuchFile(why)) => log!("no file: {why}"),
                Err(TableError::BadFile(why)) => log!("bad file: {why}"),
                Err(TableError::NotAllowed(why)) => log!("not allowed: {why}"),
                other => log!("{other:?}"),
            }
        }
        Ok(())
    }

    /// A list's rows from a file and back into it.
    fn list_files(call: Call) -> Result<(), TableError> {
        let list = call.this().value::<List>("times").expect("it has one");
        list.read_csv("times.csv")?;
        log!("{:?}", list.read::<Time>());
        log!("{}", list.write_csv(None).expect_err("it remembers none"));
        list.write_csv("left.csv")
    }

    /// Searches a table for what it doesn't hold, `count` times.
    fn in_vain(_call: Call, table: Object, count: Int) -> Result<(), TableError> {
        let table = table.table().expect("it is one");
        let mut found = 0;
        for _ in 0..count {
            found += table.count(column(Column(1)).is(-1))?;
        }
        log!("{found}");
        Ok(())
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
        let (at, last) = (Column(1), (rows - 1) as Float * 0.5);
        let found = |row: Result<Option<Row>, TableError>| row.expect("it can be looked for");
        // An odd step visits rows all over the table.
        let entries = (0..count).map(|n| n * 7919 % rows);
        let read = |row: Option<Row>| table.get::<Float>(at, row.expect("it has one")).unwrap_or_default();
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
            // A search comes to the last row, or to every one.
            "find" => (0..count).map(|_| read(found(table.find(column(at).is(black_box(last)))))).sum(),
            "find both" => (0..count).map(|_| read(found(table.find(column(at).above(-1.0).and(column(at).is(black_box(last))))))).sum(),
            "find entry" => entries.map(|entry| read(found(table.find(column(Column(0)).is(entry))))).sum(),
            "count" => (0..count).map(|_| table.count(column(at).is(black_box(last))).expect("it can be counted") as Float).sum(),
            "sum" => (0..count).map(|_| table.sum::<Float>(at).ok().flatten().unwrap_or_default()).sum(),
            "column" => (0..count).map(|_| table.read_column::<Float>(at).into_iter().flatten().sum::<Float>()).sum(),
            _ => panic!("no way called {how}"),
        };
        log!("{sum}");
    }
}
