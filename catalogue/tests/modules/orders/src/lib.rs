//! Hooks that read a table from a CSV file and write one (ADR 0047), for `tests/run_files.rs`.

use crabsim_guest::*;

hook! {
    /// Takes the orders from `file`, or from the one the table remembers, if it is there.
    fn read(_call: Call, orders: Object, file: String) -> Result<(), TableError> {
        let table = orders.table().expect("it is one");
        let file = (!file.is_empty()).then_some(&*file);
        match table.read_csv(file) {
            Err(why @ (TableError::NoSuchFile(_) | TableError::BadFile(_))) => log!("{why}"),
            read => read?,
        }
        log!("{} rows", table.rows());
        Ok(())
    }

    /// Notes each MU leaving in the table `done` and writes it into `file`, a random number with it.
    fn write(call: Call, done: Object, file: String) -> Result<(), TableError> {
        let table = done.table().expect("it is one");
        table.append([Cell::from(table.rows() as i64 + 1), call.this().random().into()])?;
        table.write_csv(&*file)
    }

    /// Writes the table and ends the run.
    fn write_and_fail(_call: Call, done: Object) -> Result<(), TableError> {
        let table = done.table().expect("it is one");
        table.write_csv("until-then.csv")?;
        table.write_csv("../outside.csv")
    }
}
