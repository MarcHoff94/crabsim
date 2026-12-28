//! crabsim's functions as numbers: imported from `crabsim` in WebAssembly, or called on the host
//! directly in native mode. Everything above this is the same on both.

#[cfg(target_arch = "wasm32")]
mod imports {
    #[link(wasm_import_module = "crabsim")]
    unsafe extern "C" {
        pub fn now() -> i64;
        pub fn object_count() -> i32;
        pub fn object_kind(o: i32) -> i32;
        pub fn object_name(o: i32, ptr: i32, cap: i32) -> i32;
        pub fn find_object(ptr: i32, len: i32) -> i32;
        pub fn successor_count(o: i32) -> i32;
        pub fn successor(o: i32, i: i32) -> i32;
        pub fn predecessor_count(o: i32) -> i32;
        pub fn predecessor(o: i32, i: i32) -> i32;
        pub fn process_time(o: i32) -> i64;
        pub fn object_state(o: i32) -> i32;
        pub fn mus_held(o: i32) -> i32;
        pub fn content(o: i32, i: i32) -> i64;
        pub fn statistic(o: i32, which: i32) -> f64;
        pub fn mu_kind(mu: i32) -> i32;
        pub fn mu_class_name(kind: i32, ptr: i32, cap: i32) -> i32;
        pub fn mu_location(mu: i32) -> i32;
        pub fn mu_left_source(mu: i32) -> i64;
        pub fn param_int(i: i32) -> i64;
        pub fn param_float(i: i32) -> f64;
        pub fn param_text(i: i32, ptr: i32, cap: i32) -> i32;
        pub fn change_int(new: i32) -> i64;
        pub fn change_float(new: i32) -> f64;
        pub fn change_text(new: i32, ptr: i32, cap: i32) -> i32;
        pub fn random(o: i32) -> f64;
        pub fn move_mu(mu: i32, to: i32) -> i32;
        pub fn place_mu(mu: i32, to: i32, at: f64, point: i32) -> i32;
        pub fn set_process_time(o: i32, millis: i64) -> i32;
        pub fn set_work_time(o: i32, mu: i32, millis: i64) -> i32;
        pub fn pause(o: i32, on: i32) -> i32;
        pub fn stop(o: i32, on: i32) -> i32;
        pub fn call_at(after: i64, data: i32) -> i32;
        pub fn refusal(ptr: i32, cap: i32) -> i32;
        pub fn log(ptr: i32, len: i32);
        pub fn fail(ptr: i32, len: i32);
        pub fn find_attribute(ptr: i32, len: i32) -> i32;
        pub fn mu_value(mu: i32, attribute: i32) -> f64;
        pub fn set_mu_value(mu: i32, attribute: i32, value: f64) -> i32;
        pub fn object_value(o: i32, attribute: i32) -> f64;
        pub fn set_object_value(o: i32, attribute: i32, value: f64) -> i32;
        pub fn text(value: i32, ptr: i32, cap: i32) -> i32;
        pub fn text_value(ptr: i32, len: i32) -> i32;
        pub fn give_int(value: i64);
        pub fn give_float(value: f64);
        pub fn table_of(o: i32) -> i32;
        pub fn table_rows(table: i32) -> i32;
        pub fn table_columns(table: i32) -> i32;
        pub fn column_named(table: i32, ptr: i32, len: i32) -> i32;
        pub fn column_of_object(table: i32, o: i32) -> i32;
        pub fn column_of_class(table: i32, class: i32) -> i32;
        pub fn column_of_mu(table: i32, mu: i32) -> i32;
        pub fn row_of(table: i32, what: i32, entry: f64) -> i32;
        pub fn row_named(table: i32, ptr: i32, len: i32) -> i32;
        pub fn row_of_mu(table: i32, mu: i32) -> i32;
        pub fn cell(table: i32, column: i32, row: i32) -> f64;
        pub fn read_column(table: i32, column: i32, ptr: i32, cap: i32) -> i32;
        pub fn read_row(table: i32, row: i32, ptr: i32, cap: i32) -> i32;
        pub fn set_cell(table: i32, column: i32, row: i32, value: f64) -> i32;
        pub fn append_row(table: i32, ptr: i32, count: i32) -> i32;
        pub fn delete_row(table: i32, row: i32) -> i32;
        pub fn restore_table(table: i32) -> i32;
        pub fn find_class(ptr: i32, len: i32) -> i32;
        pub fn class_name(class: i32, ptr: i32, cap: i32) -> i32;
        pub fn class_of_mu(mu: i32) -> i32;
        pub fn class_of_object(o: i32) -> i32;
        pub fn load_count(mu: i32) -> i32;
        pub fn load_mu(mu: i32, at: i32) -> i64;
        pub fn load_onto(mu: i32, carrier: i32, place: i32) -> i32;
        pub fn unload_to(mu: i32, to: i32) -> i32;
        pub fn find_row(table: i32, from: i32, ptr: i32, count: i32) -> i32;
        pub fn count_rows(table: i32, ptr: i32, count: i32) -> i32;
        pub fn find_rows(table: i32, ptr: i32, count: i32) -> i32;
        pub fn found_rows(ptr: i32, cap: i32) -> i32;
        pub fn column_figure(table: i32, column: i32, which: i32) -> f64;
        pub fn insert_rows(table: i32, before: i32, width: i32, ptr: i32, count: i32) -> i32;
        pub fn copy_rows(table: i32, from: i32) -> i32;
        pub fn delete_rows(table: i32, ptr: i32, count: i32) -> i32;
        pub fn delete_range(table: i32, from: i32, to: i32) -> i32;
        pub fn clear_table(table: i32) -> i32;
        pub fn sort_table(table: i32, ptr: i32, count: i32) -> i32;
        pub fn take_row(table: i32, last: i32, ptr: i32, cap: i32) -> i32;
        pub fn current_order(o: i32) -> i32;
        pub fn refusal_kind() -> i32;
        pub fn read_csv(table: i32, ptr: i32, len: i32) -> i32;
        pub fn write_csv(table: i32, ptr: i32, len: i32) -> i32;
    }
}

/// A term of a condition, or a column to sort by, numbered as crabsim's interface numbers them.
#[derive(Debug, Clone, Copy)]
pub struct Term<'a> {
    pub op: i32,
    pub kind: i32,
    /// A column's place, or its name.
    pub column: Result<i32, &'a str>,
    pub text: &'a str,
    pub value: f64,
}

impl Term<'_> {
    /// Joins the two terms before it.
    pub const fn join(op: i32) -> Term<'static> {
        Term { op, kind: 0, column: Ok(0), text: "", value: 0.0 }
    }
}

/// A term as crabsim reads it from the module's memory.
#[cfg(target_arch = "wasm32")]
#[repr(C)]
#[derive(Clone, Copy)]
struct PassedTerm {
    op: i32,
    kind: i32,
    column: i32,
    name: i32,
    text: i32,
    text_length: i32,
    value: f64,
}

/// Passes the terms on: a few, as most conditions have, without taking memory for them.
#[cfg(target_arch = "wasm32")]
fn passed<R>(terms: &[Term<'_>], pass: impl FnOnce(i32, i32) -> R) -> R {
    let term = |term: &Term<'_>| PassedTerm {
        op: term.op,
        kind: term.kind,
        column: term.column.unwrap_or_else(|name| name.as_ptr() as i32),
        name: term.column.map_or_else(|name| name.len() as i32, |_| -1),
        text: term.text.as_ptr() as i32,
        text_length: term.text.len() as i32,
        value: term.value,
    };
    if let [one] = terms {
        let one = term(one);
        return pass(&raw const one as i32, 1);
    }
    let all: Vec<PassedTerm> = terms.iter().map(term).collect();
    pass(all.as_ptr() as i32, all.len() as i32)
}

#[cfg(target_arch = "wasm32")]
pub fn find_row(table: i32, from: i32, condition: &[Term<'_>]) -> i32 {
    passed(condition, |ptr, count| unsafe { imports::find_row(table, from, ptr, count) })
}

#[cfg(target_arch = "wasm32")]
pub fn count_rows(table: i32, condition: &[Term<'_>]) -> i32 {
    passed(condition, |ptr, count| unsafe { imports::count_rows(table, ptr, count) })
}

/// Every row found, or `None`, refused.
#[cfg(target_arch = "wasm32")]
pub fn find_rows(table: i32, condition: &[Term<'_>]) -> Option<Vec<u32>> {
    let found = passed(condition, |ptr, count| unsafe { imports::find_rows(table, ptr, count) });
    let mut rows = vec![0u32; usize::try_from(found).ok()?];
    if !rows.is_empty() {
        unsafe { imports::found_rows(rows.as_mut_ptr() as i32, rows.len() as i32) };
    }
    Some(rows)
}

#[cfg(target_arch = "wasm32")]
pub fn sort_table(table: i32, by: &[Term<'_>]) -> i32 {
    passed(by, |ptr, count| unsafe { imports::sort_table(table, ptr, count) })
}

#[cfg(target_arch = "wasm32")]
pub fn insert_rows(table: i32, before: i32, width: usize, values: &[f64]) -> i32 {
    unsafe { imports::insert_rows(table, before, width as i32, values.as_ptr() as i32, values.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn delete_rows(table: i32, rows: &[u32]) -> i32 {
    unsafe { imports::delete_rows(table, rows.as_ptr() as i32, rows.len() as i32) }
}

/// The cells of the row taken, `None` where there is none or it was refused (`refusal_kind`).
#[cfg(target_arch = "wasm32")]
pub fn take_row(table: i32, last: bool) -> Option<Vec<f64>> {
    let mut cells = vec![0.0; table_columns(table).max(0) as usize];
    let count = unsafe { imports::take_row(table, last as i32, cells.as_mut_ptr() as i32, cells.len() as i32) };
    (count >= 0).then_some(cells)
}

/// Reads a text crabsim writes into a buffer, asking again with more room when it doesn't fit.
#[cfg(target_arch = "wasm32")]
fn text(fill: impl Fn(i32, i32) -> i32) -> Option<String> {
    let mut buffer = vec![0u8; 64];
    loop {
        let length = fill(buffer.as_mut_ptr() as i32, buffer.len() as i32);
        if length < 0 {
            return None;
        }
        let length = length as usize;
        if length <= buffer.len() {
            buffer.truncate(length);
            return Some(String::from_utf8_lossy(&buffer).into_owned());
        }
        buffer.resize(length, 0);
    }
}

#[cfg(target_arch = "wasm32")]
macro_rules! numbers {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(pub fn $name($($arg: $ty),*) -> $ret {
            // SAFETY: crabsim's imports take and give numbers only.
            unsafe { imports::$name($($arg),*) }
        })*
    };
}

#[cfg(not(target_arch = "wasm32"))]
macro_rules! numbers {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(pub fn $name($($arg: $ty),*) -> $ret {
            native::$name($($arg),*)
        })*
    };
}

numbers! {
    now() -> i64;
    object_count() -> i32;
    object_kind(o: i32) -> i32;
    successor_count(o: i32) -> i32;
    successor(o: i32, i: i32) -> i32;
    predecessor_count(o: i32) -> i32;
    predecessor(o: i32, i: i32) -> i32;
    process_time(o: i32) -> i64;
    object_state(o: i32) -> i32;
    mus_held(o: i32) -> i32;
    content(o: i32, i: i32) -> i64;
    statistic(o: i32, which: i32) -> f64;
    mu_kind(mu: i32) -> i32;
    mu_location(mu: i32) -> i32;
    mu_left_source(mu: i32) -> i64;
    param_int(i: i32) -> i64;
    param_float(i: i32) -> f64;
    change_int(new: i32) -> i64;
    change_float(new: i32) -> f64;
    random(o: i32) -> f64;
    move_mu(mu: i32, to: i32) -> i32;
    place_mu(mu: i32, to: i32, at: f64, point: i32) -> i32;
    set_process_time(o: i32, millis: i64) -> i32;
    set_work_time(o: i32, mu: i32, millis: i64) -> i32;
    pause(o: i32, on: i32) -> i32;
    stop(o: i32, on: i32) -> i32;
    call_at(after: i64, data: i32) -> i32;
    mu_value(mu: i32, attribute: i32) -> f64;
    set_mu_value(mu: i32, attribute: i32, value: f64) -> i32;
    object_value(o: i32, attribute: i32) -> f64;
    set_object_value(o: i32, attribute: i32, value: f64) -> i32;
    give_int(value: i64) -> ();
    give_float(value: f64) -> ();
    table_of(o: i32) -> i32;
    table_rows(table: i32) -> i32;
    table_columns(table: i32) -> i32;
    column_of_object(table: i32, o: i32) -> i32;
    column_of_class(table: i32, class: i32) -> i32;
    column_of_mu(table: i32, mu: i32) -> i32;
    row_of(table: i32, what: i32, entry: f64) -> i32;
    row_of_mu(table: i32, mu: i32) -> i32;
    cell(table: i32, column: i32, row: i32) -> f64;
    set_cell(table: i32, column: i32, row: i32, value: f64) -> i32;
    delete_row(table: i32, row: i32) -> i32;
    restore_table(table: i32) -> i32;
    class_of_mu(mu: i32) -> i32;
    class_of_object(o: i32) -> i32;
    load_count(mu: i32) -> i32;
    load_mu(mu: i32, at: i32) -> i64;
    load_onto(mu: i32, carrier: i32, place: i32) -> i32;
    unload_to(mu: i32, to: i32) -> i32;
    column_figure(table: i32, column: i32, which: i32) -> f64;
    copy_rows(table: i32, from: i32) -> i32;
    delete_range(table: i32, from: i32, to: i32) -> i32;
    clear_table(table: i32) -> i32;
    current_order(o: i32) -> i32;
    refusal_kind() -> i32;
}

#[cfg(target_arch = "wasm32")]
pub fn find_attribute(name: &str) -> i32 {
    unsafe { imports::find_attribute(name.as_ptr() as i32, name.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn object_name(o: i32) -> Option<String> {
    text(|ptr, cap| unsafe { imports::object_name(o, ptr, cap) })
}

#[cfg(target_arch = "wasm32")]
pub fn find_object(name: &str) -> i32 {
    unsafe { imports::find_object(name.as_ptr() as i32, name.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn mu_class_name(kind: i32) -> Option<String> {
    text(|ptr, cap| unsafe { imports::mu_class_name(kind, ptr, cap) })
}

#[cfg(target_arch = "wasm32")]
pub fn param_text(i: i32) -> String {
    text(|ptr, cap| unsafe { imports::param_text(i, ptr, cap) }).unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub fn change_text(new: i32) -> String {
    text(|ptr, cap| unsafe { imports::change_text(new, ptr, cap) }).unwrap_or_default()
}

/// The text a `String` attribute's value stands for.
#[cfg(target_arch = "wasm32")]
pub fn attribute_text(value: i32) -> Option<String> {
    text(|ptr, cap| unsafe { imports::text(value, ptr, cap) })
}

/// Reads a CSV file into a table, `None` being the one it remembers.
#[cfg(target_arch = "wasm32")]
pub fn read_csv(table: i32, file: Option<&str>) -> i32 {
    let (ptr, len) = file.map_or((0, -1), |file| (file.as_ptr() as i32, file.len() as i32));
    unsafe { imports::read_csv(table, ptr, len) }
}

#[cfg(target_arch = "wasm32")]
pub fn write_csv(table: i32, file: Option<&str>) -> i32 {
    let (ptr, len) = file.map_or((0, -1), |file| (file.as_ptr() as i32, file.len() as i32));
    unsafe { imports::write_csv(table, ptr, len) }
}

/// The value that stands for a text, or below 0, refused.
#[cfg(target_arch = "wasm32")]
pub fn text_value(text: &str) -> i32 {
    unsafe { imports::text_value(text.as_ptr() as i32, text.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn column_named(table: i32, name: &str) -> i32 {
    unsafe { imports::column_named(table, name.as_ptr() as i32, name.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn row_named(table: i32, name: &str) -> i32 {
    unsafe { imports::row_named(table, name.as_ptr() as i32, name.len() as i32) }
}

/// Reads the numbers crabsim writes into a buffer with room for `count`.
#[cfg(target_arch = "wasm32")]
fn numbers(count: i32, fill: impl Fn(i32, i32) -> i32) -> Vec<f64> {
    let mut buffer = vec![0.0; count.max(0) as usize];
    let read = fill(buffer.as_mut_ptr() as i32, buffer.len() as i32);
    buffer.truncate(read.max(0) as usize);
    buffer
}

#[cfg(target_arch = "wasm32")]
pub fn read_column(table: i32, column: i32) -> Vec<f64> {
    numbers(table_rows(table), |ptr, cap| unsafe { imports::read_column(table, column, ptr, cap) })
}

#[cfg(target_arch = "wasm32")]
pub fn read_row(table: i32, row: i32) -> Vec<f64> {
    numbers(table_columns(table), |ptr, cap| unsafe { imports::read_row(table, row, ptr, cap) })
}

#[cfg(target_arch = "wasm32")]
pub fn append_row(table: i32, values: &[f64]) -> i32 {
    unsafe { imports::append_row(table, values.as_ptr() as i32, values.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn find_class(name: &str) -> i32 {
    unsafe { imports::find_class(name.as_ptr() as i32, name.len() as i32) }
}

#[cfg(target_arch = "wasm32")]
pub fn class_name(class: i32) -> Option<String> {
    text(|ptr, cap| unsafe { imports::class_name(class, ptr, cap) })
}

#[cfg(target_arch = "wasm32")]
pub fn refusal() -> String {
    text(|ptr, cap| unsafe { imports::refusal(ptr, cap) }).unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub fn log(message: &str) {
    unsafe { imports::log(message.as_ptr() as i32, message.len() as i32) }
}

/// Tells crabsim what the code panicked with, before it traps.
#[cfg(target_arch = "wasm32")]
pub fn fail(message: &str) {
    unsafe { imports::fail(message.as_ptr() as i32, message.len() as i32) }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{
    append_row, attribute_text, change_text, class_name, column_named, count_rows, delete_rows, find_attribute, find_class, find_object, find_row, find_rows, insert_rows, log, mu_class_name,
    object_name, param_text, read_column, read_csv, read_row, refusal, row_named, sort_table, take_row, text_value, write_csv,
};

/// Native mode: the same functions on the host of the call in progress.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::Term;
    use crabsim_code::native::with_host;
    use crabsim_code::terms::{CodeTerm, ColumnBy};

    fn id(n: i32) -> u32 {
        n as u32
    }

    fn found(id: Option<u32>) -> i32 {
        id.map_or(-1, |id| id as i32)
    }

    pub fn now() -> i64 {
        with_host(|host| host.now())
    }
    pub fn object_count() -> i32 {
        with_host(|host| host.object_count() as i32)
    }
    pub fn object_kind(o: i32) -> i32 {
        with_host(|host| host.object_kind(id(o)))
    }
    pub fn object_name(o: i32) -> Option<String> {
        with_host(|host| host.object_name(id(o)).map(str::to_string))
    }
    pub fn find_object(name: &str) -> i32 {
        with_host(|host| found(host.find_object(name)))
    }
    pub fn successor_count(o: i32) -> i32 {
        with_host(|host| host.successors(id(o)).len() as i32)
    }
    pub fn successor(o: i32, i: i32) -> i32 {
        with_host(|host| found(host.successors(id(o)).get(i as u32 as usize).copied()))
    }
    pub fn predecessor_count(o: i32) -> i32 {
        with_host(|host| host.predecessors(id(o)).len() as i32)
    }
    pub fn predecessor(o: i32, i: i32) -> i32 {
        with_host(|host| found(host.predecessors(id(o)).get(i as u32 as usize).copied()))
    }
    pub fn process_time(o: i32) -> i64 {
        with_host(|host| host.process_time(id(o)).unwrap_or(-1))
    }
    pub fn object_state(o: i32) -> i32 {
        with_host(|host| host.object_state(id(o)))
    }
    pub fn mus_held(o: i32) -> i32 {
        with_host(|host| host.mus_held(id(o)) as i32)
    }
    pub fn content(o: i32, i: i32) -> i64 {
        with_host(|host| host.content(id(o), i as u32).map_or(-1, i64::from))
    }
    pub fn statistic(o: i32, which: i32) -> f64 {
        with_host(|host| host.statistic(id(o), which))
    }
    pub fn mu_kind(mu: i32) -> i32 {
        with_host(|host| found(host.mu_kind(id(mu))))
    }
    pub fn mu_class_name(kind: i32) -> Option<String> {
        with_host(|host| host.mu_class_name(id(kind)).map(str::to_string))
    }
    pub fn mu_location(mu: i32) -> i32 {
        with_host(|host| found(host.mu_location(id(mu))))
    }
    pub fn mu_left_source(mu: i32) -> i64 {
        with_host(|host| host.mu_left_source(id(mu)).unwrap_or(-1))
    }
    pub fn param_int(i: i32) -> i64 {
        with_host(|host| host.param_int(i as u32))
    }
    pub fn param_float(i: i32) -> f64 {
        with_host(|host| host.param_float(i as u32))
    }
    pub fn param_text(i: i32) -> String {
        with_host(|host| host.param_text(i as u32).to_string())
    }
    pub fn change_int(new: i32) -> i64 {
        with_host(|host| host.change_int(new != 0))
    }
    pub fn change_float(new: i32) -> f64 {
        with_host(|host| host.change_float(new != 0))
    }
    pub fn change_text(new: i32) -> String {
        with_host(|host| host.change_text(new != 0).to_string())
    }
    pub fn random(o: i32) -> f64 {
        with_host(|host| host.random(id(o)))
    }
    pub fn move_mu(mu: i32, to: i32) -> i32 {
        with_host(|host| host.move_mu(id(mu), id(to)) as i32)
    }
    pub fn place_mu(mu: i32, to: i32, at: f64, point: i32) -> i32 {
        with_host(|host| host.place_mu(id(mu), id(to), at, point) as i32)
    }
    pub fn set_process_time(o: i32, millis: i64) -> i32 {
        with_host(|host| host.set_process_time(id(o), millis) as i32)
    }
    pub fn set_work_time(o: i32, mu: i32, millis: i64) -> i32 {
        with_host(|host| host.set_work_time(id(o), id(mu), millis) as i32)
    }
    pub fn pause(o: i32, on: i32) -> i32 {
        with_host(|host| host.pause(id(o), on != 0) as i32)
    }
    pub fn stop(o: i32, on: i32) -> i32 {
        with_host(|host| host.stop(id(o), on != 0) as i32)
    }
    pub fn call_at(after: i64, data: i32) -> i32 {
        with_host(|host| host.call_at(after, data as u32) as i32)
    }
    pub fn refusal() -> String {
        with_host(|host| host.refusal().to_string())
    }
    pub fn find_attribute(name: &str) -> i32 {
        with_host(|host| found(host.find_attribute(name)))
    }
    pub fn mu_value(mu: i32, attribute: i32) -> f64 {
        with_host(|host| host.mu_value(id(mu), id(attribute)))
    }
    pub fn set_mu_value(mu: i32, attribute: i32, value: f64) -> i32 {
        with_host(|host| host.set_mu_value(id(mu), id(attribute), value) as i32)
    }
    pub fn object_value(o: i32, attribute: i32) -> f64 {
        with_host(|host| host.object_value(id(o), id(attribute)))
    }
    pub fn set_object_value(o: i32, attribute: i32, value: f64) -> i32 {
        with_host(|host| host.set_object_value(id(o), id(attribute), value) as i32)
    }
    pub fn attribute_text(value: i32) -> Option<String> {
        with_host(|host| host.text(id(value)).map(str::to_string))
    }
    pub fn text_value(text: &str) -> i32 {
        with_host(|host| found(host.text_value(text)))
    }
    pub fn give_int(value: i64) {
        with_host(|host| host.give_int(value))
    }
    pub fn give_float(value: f64) {
        with_host(|host| host.give_float(value))
    }
    pub fn table_of(o: i32) -> i32 {
        with_host(|host| found(host.table_of(id(o))))
    }
    pub fn table_rows(table: i32) -> i32 {
        with_host(|host| found(host.table_size(id(table)).map(|(rows, _)| rows)))
    }
    pub fn table_columns(table: i32) -> i32 {
        with_host(|host| found(host.table_size(id(table)).map(|(_, columns)| columns)))
    }
    pub fn column_named(table: i32, name: &str) -> i32 {
        with_host(|host| found(host.column_named(id(table), name)))
    }
    pub fn column_of_object(table: i32, o: i32) -> i32 {
        with_host(|host| found(host.column_of_object(id(table), id(o))))
    }
    pub fn column_of_class(table: i32, class: i32) -> i32 {
        with_host(|host| found(host.column_of_class(id(table), id(class))))
    }
    pub fn column_of_mu(table: i32, mu: i32) -> i32 {
        with_host(|host| found(host.column_of_mu(id(table), id(mu))))
    }
    pub fn row_of(table: i32, what: i32, entry: f64) -> i32 {
        with_host(|host| found(host.row_of(id(table), what, entry)))
    }
    pub fn row_named(table: i32, name: &str) -> i32 {
        with_host(|host| found(host.row_named(id(table), name)))
    }
    pub fn row_of_mu(table: i32, mu: i32) -> i32 {
        with_host(|host| found(host.row_of_mu(id(table), id(mu))))
    }
    pub fn cell(table: i32, column: i32, row: i32) -> f64 {
        with_host(|host| host.cell(id(table), id(column), id(row)))
    }
    pub fn read_column(table: i32, column: i32) -> Vec<f64> {
        with_host(|host| host.column(id(table), id(column)).to_vec())
    }
    pub fn read_row(table: i32, row: i32) -> Vec<f64> {
        with_host(|host| host.row(id(table), id(row)).collect())
    }
    pub fn set_cell(table: i32, column: i32, row: i32, value: f64) -> i32 {
        with_host(|host| host.set_cell(id(table), id(column), id(row), value) as i32)
    }
    pub fn append_row(table: i32, values: &[f64]) -> i32 {
        with_host(|host| host.append_row(id(table), values) as i32)
    }
    pub fn delete_row(table: i32, row: i32) -> i32 {
        with_host(|host| host.delete_row(id(table), id(row)) as i32)
    }
    pub fn restore_table(table: i32) -> i32 {
        with_host(|host| host.restore_table(id(table)) as i32)
    }
    /// Each term as crabsim takes it, by `of`.
    fn passed<'a, T>(terms: &[Term<'a>], of: impl Fn(CodeTerm<'a>) -> Option<T>) -> Vec<T> {
        let term = |term: &Term<'a>| CodeTerm {
            op: term.op,
            kind: term.kind,
            column: term.column.map_or_else(ColumnBy::Name, |place| ColumnBy::Place(id(place))),
            text: term.text,
            value: term.value,
        };
        terms.iter().map(|each| of(term(each)).expect("written with crabsim's numbers")).collect()
    }
    pub fn find_row(table: i32, from: i32, condition: &[Term<'_>]) -> i32 {
        with_host(|host| host.find_row(id(table), id(from), &passed(condition, CodeTerm::condition)))
    }
    pub fn count_rows(table: i32, condition: &[Term<'_>]) -> i32 {
        with_host(|host| host.count_rows(id(table), &passed(condition, CodeTerm::condition)))
    }
    pub fn find_rows(table: i32, condition: &[Term<'_>]) -> Option<Vec<u32>> {
        with_host(|host| (host.find_rows(id(table), &passed(condition, CodeTerm::condition)) >= 0).then(|| host.found_rows().to_vec()))
    }
    pub fn sort_table(table: i32, by: &[Term<'_>]) -> i32 {
        with_host(|host| host.sort_table(id(table), &passed(by, CodeTerm::sort)) as i32)
    }
    pub fn insert_rows(table: i32, before: i32, width: usize, values: &[f64]) -> i32 {
        with_host(|host| host.insert_rows(id(table), before, width as u32, values) as i32)
    }
    pub fn delete_rows(table: i32, rows: &[u32]) -> i32 {
        with_host(|host| host.delete_rows(id(table), rows.to_vec()) as i32)
    }
    pub fn take_row(table: i32, last: bool) -> Option<Vec<f64>> {
        with_host(|host| host.take_row(id(table), last))
    }
    pub fn column_figure(table: i32, column: i32, which: i32) -> f64 {
        with_host(|host| host.column_figure(id(table), id(column), which))
    }
    pub fn copy_rows(table: i32, from: i32) -> i32 {
        with_host(|host| host.copy_rows(id(table), id(from)) as i32)
    }
    pub fn delete_range(table: i32, from: i32, to: i32) -> i32 {
        with_host(|host| host.delete_range(id(table), id(from), to) as i32)
    }
    pub fn clear_table(table: i32) -> i32 {
        with_host(|host| host.clear_table(id(table)) as i32)
    }
    pub fn read_csv(table: i32, file: Option<&str>) -> i32 {
        with_host(|host| host.read_csv(id(table), file) as i32)
    }
    pub fn write_csv(table: i32, file: Option<&str>) -> i32 {
        with_host(|host| host.write_csv(id(table), file) as i32)
    }
    pub fn current_order(o: i32) -> i32 {
        with_host(|host| found(host.current_order(id(o))))
    }
    pub fn refusal_kind() -> i32 {
        with_host(|host| host.refusal_kind())
    }
    pub fn find_class(name: &str) -> i32 {
        with_host(|host| found(host.find_class(name)))
    }
    pub fn class_name(class: i32) -> Option<String> {
        with_host(|host| host.class_name(id(class)).map(str::to_string))
    }
    pub fn class_of_mu(mu: i32) -> i32 {
        with_host(|host| found(host.class_of_mu(id(mu))))
    }
    pub fn class_of_object(o: i32) -> i32 {
        with_host(|host| found(host.class_of_object(id(o))))
    }
    pub fn load_count(mu: i32) -> i32 {
        with_host(|host| host.load_count(id(mu)) as i32)
    }
    pub fn load_mu(mu: i32, at: i32) -> i64 {
        with_host(|host| host.load_mu(id(mu), at as u32).map_or(-1, i64::from))
    }
    pub fn load_onto(mu: i32, carrier: i32, place: i32) -> i32 {
        with_host(|host| host.load_onto(id(mu), id(carrier), place) as i32)
    }
    pub fn unload_to(mu: i32, to: i32) -> i32 {
        with_host(|host| host.unload_to(id(mu), id(to)) as i32)
    }
    pub fn log(message: &str) {
        with_host(|host| host.log(message))
    }
}
