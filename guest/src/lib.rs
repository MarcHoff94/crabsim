//! Writing crabsim user code in Rust (ADR 0029, spec issue 156).
//!
//! A code module is a crate of type `cdylib` holding hook functions written with [`hook!`],
//! compiled for `wasm32-unknown-unknown` into a models folder's `code/` folder. A model's hooks
//! name its functions as `<module>.<function>` with parameter values, which crabsim checks against
//! what each function declares before the run:
//!
//! ```ignore
//! use crabsim_guest::*;
//!
//! hook! {
//!     /// Sends every n-th MU to `left` and the others to `right`.
//!     fn every_nth(_call: Call, n: Int, left: Object, right: Object) -> Answer {
//!         let count = with_state(|count: &mut i64| { *count += 1; *count });
//!         Answer::Successor(if count % n == 0 { left } else { right })
//!     }
//! }
//! ```
//!
//! Code reads the run through [`Object`], [`Mu`] and [`now`], and changes it only through actions,
//! such as [`Mu::move_to`], which crabsim carries out or refuses with a [`Refusal`]. It keeps its
//! own state in [`with_state`], which crabsim clears at Reset and copies into every checkpoint.
//!
//! The same crate compiles natively too, for debugging: a test registers its functions in a
//! `NativeModule` (see [`native`]) and runs the model with them in its own process.

mod sys;
mod tables;

pub use tables::{
    ascending, column, descending, value, Cell, Class, Column, ColumnKey, ColumnName, ColumnTest, Condition, List, Row, RowKey, Rows, SortKey, Sorting, Table, TableError, TakenRow, Value,
};

use std::any::Any;

/// The interface version this crate speaks, which every function it declares carries.
pub const INTERFACE_VERSION: u32 = 1;

/// The additions to the interface since its version began that this crate speaks, declared with
/// the version as `1.<addition>`: 1, observers' calls (ADR 0038); 2, observers' rows, each call
/// giving its attribute's old and new value as a `Change<T>` (ADR 0038 as amended); 3, functions
/// declaring what they give back, a process time by code, the measures and objects' own attributes;
/// 4, tables and classes (ADR 0044); 5, searching, sorting and changing a table's rows (ADR 0047).
pub const INTERFACE_ADDITION: u32 = 6;

/// A whole-number parameter.
pub type Int = i64;
/// A number parameter.
pub type Float = f64;
/// A true or false parameter.
pub type Bool = bool;
/// A text parameter's name before ADR 0044, still read: `String`.
pub type Text = String;

/// A length of simulation time, or a point in it, in whole milliseconds, as crabsim keeps time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Time(pub i64);

impl Time {
    pub const fn from_millis(millis: i64) -> Time {
        Time(millis)
    }
    pub const fn from_secs(secs: i64) -> Time {
        Time(secs * 1000)
    }
    pub fn from_secs_f64(secs: f64) -> Time {
        Time((secs * 1000.0).round() as i64)
    }
    pub const fn millis(self) -> i64 {
        self.0
    }
    pub fn secs(self) -> f64 {
        self.0 as f64 / 1000.0
    }
}

impl std::ops::Add for Time {
    type Output = Time;
    fn add(self, other: Time) -> Time {
        Time(self.0 + other.0)
    }
}

impl std::ops::Sub for Time {
    type Output = Time;
    fn sub(self, other: Time) -> Time {
        Time(self.0 - other.0)
    }
}

/// A type of measure: a number in one unit, so a length can't be taken for a speed.
macro_rules! measures {
    ($($(#[$meta:meta])* $name:ident, $read:ident;)*) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
            pub struct $name(pub f64);

            impl $name {
                pub const fn $read(self) -> f64 {
                    self.0
                }
            }
        )*
    };
}

measures! {
    /// A length, in metres.
    Length, metres;
    /// A speed, in metres a second.
    Speed, metres_per_second;
    /// A part of a whole, 1 being all of it: 97% is `Share(0.97)`.
    Share, of_one;
    /// An angle, in degrees.
    Angle, degrees;
}

/// An object of the model, by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Object(pub u32);

/// An MU in the run, by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mu(pub u32);

/// Why crabsim refused an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}

fn done(outcome: i32) -> Result<(), Refusal> {
    if outcome != 0 { Ok(()) } else { Err(Refusal(sys::refusal())) }
}

fn some_id(id: i32) -> Option<u32> {
    (id >= 0).then_some(id as u32)
}

/// What a distribution answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The object's own distribution strategy chooses, as without code.
    Default,
    /// The object keeps the MU until code moves it, offering no other on meanwhile; once code
    /// has moved it, the object offers its next MU on, asking again. Nothing else ends a hold.
    Hold,
    /// This successor, which the MU then waits for alone.
    Successor(Object),
}

/// What a hook function returns: an answer, nothing (the default), a value, such as a process
/// time's [`Time`], or a result whose error ends the run with its message, so actions can use `?`.
pub trait IntoAnswer {
    /// What it is, as the function declares it: `Answer`, `()` or a type.
    const GIVES: &'static str = "Answer";
    fn into_answer(self) -> i32;
}

/// The values a function can give back, each through one of crabsim's two functions for it.
macro_rules! gives {
    ($($ty:ty, $name:literal, $give:ident, |$value:ident| $number:expr;)*) => {
        $(impl IntoAnswer for $ty {
            const GIVES: &'static str = $name;
            fn into_answer(self) -> i32 {
                let $value = self;
                sys::$give($number);
                -1
            }
        })*
    };
}

gives! {
    i64, "Int", give_int, |value| value;
    bool, "Bool", give_int, |value| i64::from(value);
    Time, "Time", give_int, |value| value.0;
    Object, "Object", give_int, |value| i64::from(value.0);
    f64, "Float", give_float, |value| value;
    Length, "Length", give_float, |value| value.0;
    Speed, "Speed", give_float, |value| value.0;
    Share, "Share", give_float, |value| value.0;
    Angle, "Angle", give_float, |value| value.0;
}

impl IntoAnswer for Answer {
    fn into_answer(self) -> i32 {
        match self {
            Answer::Default => -1,
            Answer::Hold => -2,
            Answer::Successor(Object(id)) => id as i32,
        }
    }
}

impl IntoAnswer for () {
    const GIVES: &'static str = "()";
    fn into_answer(self) -> i32 {
        -1
    }
}

impl<T: IntoAnswer, E: std::fmt::Display> IntoAnswer for Result<T, E> {
    const GIVES: &'static str = T::GIVES;
    fn into_answer(self) -> i32 {
        match self {
            Ok(answer) => answer.into_answer(),
            Err(error) => panic!("{error}"),
        }
    }
}

/// Where along an MU a hook on entry or exit runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    Front,
    BookingPoint,
    Rear,
}

impl Point {
    fn of(code: i32) -> Point {
        match code {
            1 => Point::Front,
            3 => Point::Rear,
            _ => Point::BookingPoint,
        }
    }

    fn code(self) -> i32 {
        match self {
            Point::Front => 1,
            Point::BookingPoint => 2,
            Point::Rear => 3,
        }
    }
}

/// Why a hook function is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// The call's MU came into the call's object.
    Entry { at: Point },
    /// The call's MU left the call's object for `to`.
    Exit { at: Point, to: Object },
    /// The call's MU wants to leave the call's object: which successor gets it?
    Distribution,
    /// The call's MU came into the call's object, a Station: how long is it worked on? Answered by
    /// the [`Time`] the function gives back.
    ProcessTime,
    /// A timer the code started, with the number it gave.
    Timer { data: u32 },
    BeforeInit,
    AfterInit,
    BeforeReset,
    AfterReset,
    /// An attribute an observer's row (`on_change`) observes changed: of the call's object, or
    /// of the call's MU, which the call's object holds or carries. The function's `Change<T>`
    /// parameter gives its old and new value.
    Changed { attribute: Observed },
}

/// Which attribute an observer's row observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// The object's state, which `Object::state` reads: a `Change<State>`.
    State,
    /// Whether the object is in this state, yes or no: a `Change<Bool>`.
    Is(State),
    /// How many MUs the object holds: a `Change<Int>`.
    Mus,
    /// A Station's process time: a `Change<Time>`.
    ProcessTime,
    /// An attribute the MU's class or the object declares, of its declared type.
    Attribute(Attribute),
}

/// An MU's or an object's own attribute, as a call names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute(u32);

impl Attribute {
    /// Whether it is the attribute of this name.
    pub fn is(self, name: &str) -> bool {
        sys::find_attribute(name) == self.0 as i32
    }

    pub fn id(self) -> u32 {
        self.0
    }
}

/// A call of a hook function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub kind: CallKind,
    object: Option<Object>,
    mu: Option<Mu>,
}

impl Call {
    #[doc(hidden)]
    pub fn decode(kind: i32, object: i32, mu: i32, extra: i32) -> Call {
        let point = Point::of(kind >> 8);
        let kind = match kind & 0xff {
            0 => CallKind::Entry { at: point },
            1 => CallKind::Exit { at: point, to: Object(extra as u32) },
            2 => CallKind::Distribution,
            3 => CallKind::Timer { data: extra as u32 },
            4 => CallKind::BeforeInit,
            5 => CallKind::AfterInit,
            6 => CallKind::BeforeReset,
            8 => {
                let attribute = match (kind >> 8) & 0xff {
                    0 => Observed::State,
                    1 => Observed::Mus,
                    2 => Observed::ProcessTime,
                    4 => Observed::Is(State::of(kind >> 16)),
                    _ => Observed::Attribute(Attribute((kind as u32) >> 16)),
                };
                CallKind::Changed { attribute }
            }
            9 => CallKind::ProcessTime,
            _ => CallKind::AfterReset,
        };
        Call { kind, object: some_id(object).map(Object), mu: some_id(mu).map(Mu) }
    }

    /// The object whose hook this is, if it is an object's.
    pub fn object(&self) -> Option<Object> {
        self.object
    }

    /// The object whose hook this is.
    ///
    /// # Panics
    /// For the model's hooks and timers, which are no object's.
    pub fn this(&self) -> Object {
        self.object.expect("this hook is no object's")
    }

    /// The MU the call is about, if any.
    pub fn mu(&self) -> Option<Mu> {
        self.mu
    }
}

/// An object's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Source,
    Station,
    Buffer,
    Drain,
    Conveyor,
    CrossConveyor,
    Table,
}

/// What an object is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    /// Busy, or for a Buffer, holding.
    Busy,
    Blocked,
    Receiving,
    /// Failed, or stopped by hand.
    Failed,
    Paused,
    /// A Station taking an MU in, for its load time.
    Loading,
    /// A Station handing a finished MU over, for its unload time.
    Unloading,
    /// An Assembly station holding its main MU while parts are missing.
    WaitingForParts,
}

impl State {
    /// A state as crabsim numbers it.
    fn of(code: i32) -> State {
        match code {
            1 => State::Busy,
            2 => State::Blocked,
            3 => State::Receiving,
            4 => State::Failed,
            5 => State::Paused,
            6 => State::Loading,
            7 => State::Unloading,
            8 => State::WaitingForParts,
            _ => State::Idle,
        }
    }
}

impl Object {
    pub fn id(self) -> u32 {
        self.0
    }

    fn n(self) -> i32 {
        self.0 as i32
    }

    pub fn name(self) -> String {
        sys::object_name(self.n()).unwrap_or_default()
    }

    pub fn kind(self) -> Option<Kind> {
        Some(match sys::object_kind(self.n()) {
            0 => Kind::Source,
            1 => Kind::Station,
            2 => Kind::Buffer,
            3 => Kind::Drain,
            4 => Kind::Conveyor,
            5 => Kind::CrossConveyor,
            6 => Kind::Table,
            _ => return None,
        })
    }

    /// The table it is, if it is one placed in the model (ADR 0044). An object's own attribute of
    /// the type `Table` is read with `value::<Table>` instead.
    pub fn table(self) -> Option<Table> {
        some_id(sys::table_of(self.n())).map(Table)
    }

    /// For a Source working off an order list, the row of the order it is at: every row before it is
    /// done, so `orders.delete_rows(..at)?` keeps a list code adds to from growing past its row
    /// limit. Past the last order it is the place after the last row, and a last order that is done
    /// stays the one it is at until another follows. `None` for an object without an order list. Of
    /// several Sources with one list the one that is least far decides: take the smallest.
    pub fn current_order(self) -> Option<Row> {
        some_id(sys::current_order(self.n())).map(Row)
    }

    /// Its successors, in the order of its exits.
    pub fn successors(self) -> Vec<Object> {
        (0..sys::successor_count(self.n())).filter_map(|i| self.successor(i as usize)).collect()
    }

    /// Its successor at this exit, counted from 0.
    pub fn successor(self, exit: usize) -> Option<Object> {
        some_id(sys::successor(self.n(), exit as i32)).map(Object)
    }

    pub fn predecessors(self) -> Vec<Object> {
        (0..sys::predecessor_count(self.n())).filter_map(|i| some_id(sys::predecessor(self.n(), i)).map(Object)).collect()
    }

    /// A Station's process time now.
    pub fn process_time(self) -> Option<Time> {
        let millis = sys::process_time(self.n());
        (millis >= 0).then_some(Time(millis))
    }

    pub fn state(self) -> State {
        State::of(sys::object_state(self.n()))
    }

    /// How many MUs it holds.
    pub fn mus_held(self) -> usize {
        sys::mus_held(self.n()) as usize
    }

    /// The MUs it holds: a copy, so changing it changes nothing. For a Buffer in the order they
    /// came in, for a conveyor front first.
    pub fn contents(self) -> Vec<Mu> {
        (0..self.mus_held()).filter_map(|i| self.content(i)).collect()
    }

    /// The MU it holds at this place, counted from 0.
    pub fn content(self, index: usize) -> Option<Mu> {
        let id = sys::content(self.n(), index as i32);
        (id >= 0).then_some(Mu(id as u32))
    }

    fn statistic(self, which: i32) -> f64 {
        sys::statistic(self.n(), which)
    }

    /// The share of time it was busy since statistics began, NaN before any time passed.
    pub fn busy_share(self) -> f64 {
        self.statistic(0)
    }
    pub fn blocked_share(self) -> f64 {
        self.statistic(1)
    }
    pub fn idle_share(self) -> f64 {
        self.statistic(2)
    }
    pub fn failed_share(self) -> f64 {
        self.statistic(3)
    }
    pub fn paused_share(self) -> f64 {
        self.statistic(4)
    }
    pub fn mus_in(self) -> u64 {
        self.statistic(5) as u64
    }
    pub fn mus_out(self) -> u64 {
        self.statistic(6) as u64
    }
    pub fn mean_contents(self) -> f64 {
        self.statistic(7)
    }
    pub fn mus_per_hour(self) -> f64 {
        self.statistic(8)
    }

    /// The next random number in `[0, 1)` from this object's stream for code, which the seed
    /// gives, so the same seed gives the same numbers.
    pub fn random(self) -> f64 {
        sys::random(self.n())
    }

    /// Changes a Station's process time from its next MU on.
    pub fn set_process_time(self, time: Time) -> Result<(), Refusal> {
        done(sys::set_process_time(self.n(), time.0))
    }

    /// Gives the MU in work at this Station this much work from now.
    pub fn set_work_time(self, mu: Mu, time: Time) -> Result<(), Refusal> {
        done(sys::set_work_time(self.n(), mu.0 as i32, time.0))
    }

    /// Its value of an attribute of its own (ADR 0044), read as the attribute's type:
    /// `call.this().value::<Time>("setup")`. `None` if it has no such attribute.
    pub fn value<T: AttributeValue>(self, attribute: &str) -> Option<T> {
        let id = sys::find_attribute(attribute);
        if id < 0 {
            return None;
        }
        let value = sys::object_value(self.n(), id);
        (!value.is_nan()).then(|| T::of(value))
    }

    /// Sets its value of an attribute of its own.
    pub fn set_value<T: AttributeValue>(self, attribute: &str, value: T) -> Result<(), Refusal> {
        let id = sys::find_attribute(attribute);
        if id < 0 {
            return Err(Refusal(format!("the model has no attribute named {attribute}")));
        }
        done(sys::set_object_value(self.n(), id, value.number()?))
    }

    /// Pauses it, or ends the pause.
    pub fn pause(self, on: bool) -> Result<(), Refusal> {
        done(sys::pause(self.n(), on as i32))
    }

    /// Stops it by hand, or ends the stop.
    pub fn stop(self, on: bool) -> Result<(), Refusal> {
        done(sys::stop(self.n(), on as i32))
    }
}

impl Mu {
    pub fn id(self) -> u32 {
        self.0
    }

    fn n(self) -> i32 {
        self.0 as i32
    }

    /// Its kind's place in the model's list of MU kinds.
    pub fn kind(self) -> Option<u32> {
        some_id(sys::mu_kind(self.n()))
    }

    /// The name of its MU class.
    pub fn class(self) -> Option<String> {
        self.kind().and_then(|kind| sys::mu_class_name(kind as i32))
    }

    /// The object holding it, if it is in the run.
    pub fn location(self) -> Option<Object> {
        some_id(sys::mu_location(self.n())).map(Object)
    }

    /// When it left its Source, if the call is about it.
    pub fn left_source(self) -> Option<Time> {
        let millis = sys::mu_left_source(self.n());
        (millis >= 0).then_some(Time(millis))
    }

    /// Moves it from wherever it is into `to`, connected or not, if `to` takes it now.
    pub fn move_to(self, to: Object) -> Result<(), Refusal> {
        done(sys::move_mu(self.n(), to.n()))
    }

    /// Puts it on a conveyor with its `point` `at` metres from the start.
    pub fn place_on(self, conveyor: Object, at: f64, point: Point) -> Result<(), Refusal> {
        done(sys::place_mu(self.n(), conveyor.n(), at, point.code()))
    }

    /// Its value of an attribute its class declares (ADR 0036): an int, a bool (1 or 0), a time
    /// in milliseconds or a float. `None` if its class has no such attribute.
    pub fn get(self, attribute: &str) -> Option<f64> {
        let id = sys::find_attribute(attribute);
        if id < 0 {
            return None;
        }
        let value = sys::mu_value(self.n(), id);
        (!value.is_nan()).then_some(value)
    }

    /// Sets its value of an attribute its class declares.
    pub fn set(self, attribute: &str, value: f64) -> Result<(), Refusal> {
        let id = sys::find_attribute(attribute);
        if id < 0 {
            return Err(Refusal(format!("the model has no MU attribute named {attribute}")));
        }
        done(sys::set_mu_value(self.n(), id, value))
    }

    /// Its value of an attribute its class declares, read as the attribute's type:
    /// `mu.value::<String>("recipe")`. `None` if its class has no such attribute.
    pub fn value<T: AttributeValue>(self, attribute: &str) -> Option<T> {
        self.get(attribute).map(T::of)
    }

    /// Sets its value of an attribute its class declares, as the attribute's type.
    pub fn set_value<T: AttributeValue>(self, attribute: &str, value: T) -> Result<(), Refusal> {
        self.set(attribute, value.number()?)
    }

    /// Takes it out of the object holding it and loads it onto `carrier`, which an object holds, at
    /// `place` or the carrier's first free place.
    pub fn load_onto(self, carrier: Mu, place: Option<u32>) -> Result<(), Refusal> {
        done(sys::load_onto(self.n(), carrier.n(), place.map_or(-1, |place| place as i32)))
    }

    /// Takes it off its carrier into `to`, if `to` takes it now.
    pub fn unload_to(self, to: Object) -> Result<(), Refusal> {
        done(sys::unload_to(self.n(), to.n()))
    }

    /// The MUs it carries, in place order.
    pub fn load(self) -> Vec<Mu> {
        (0..sys::load_count(self.n())).filter_map(|at| u32::try_from(sys::load_mu(self.n(), at)).ok().map(Mu)).collect()
    }
}

/// The simulation time now.
pub fn now() -> Time {
    Time(sys::now())
}

/// The object with this name, if the model has one. Better given as an `Object` parameter, which
/// crabsim checks before the run.
pub fn find(name: &str) -> Option<Object> {
    some_id(sys::find_object(name)).map(Object)
}

/// Every object of the model, by id.
pub fn objects() -> impl Iterator<Item = Object> {
    (0..sys::object_count() as u32).map(Object)
}

/// Logs a line, which crabsim gives the time, the hook's object and its function.
pub fn log(message: &str) {
    sys::log(message)
}

/// Logs a formatted line.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log(&format!($($arg)*)) };
}

/// Calls this hook's function again, with its parameters, `after` from now, as a timer with
/// `data`.
pub fn call_after(after: Time, data: u32) -> Result<(), Refusal> {
    done(sys::call_at(after.0, data as i32))
}

/// Runs `f` with this module's state of type `T` for the run, made with `T::default()` the first
/// time. crabsim clears it at Reset and copies it into every checkpoint.
pub fn with_state<T: Any + Clone + Default + Send + Sync, R>(f: impl FnOnce(&mut T) -> R) -> R {
    #[cfg(target_arch = "wasm32")]
    {
        use std::any::TypeId;
        use std::cell::RefCell;
        thread_local! {
            static STATES: RefCell<Vec<(TypeId, Box<dyn Any>)>> = const { RefCell::new(Vec::new()) };
        }
        // Taken out while `f` runs, so `f` may use another type's state.
        let mut state: Box<dyn Any> = STATES.with_borrow_mut(|states| match states.iter().position(|(id, _)| *id == TypeId::of::<T>()) {
            Some(at) => states.swap_remove(at).1,
            None => Box::new(T::default()),
        });
        let result = f(state.downcast_mut::<T>().expect("kept under its own type"));
        STATES.with_borrow_mut(|states| states.push((TypeId::of::<T>(), state)));
        result
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        crabsim_code::native::with_state(f)
    }
}

/// A type an attribute of an MU class or an object can have, which a run holds as a number: a
/// `Time` in milliseconds, a `Bool` as 1 or 0, an `Object` by its id, a `String`, and a word of an
/// enum, as the place of its text.
pub trait AttributeValue: Sized {
    #[doc(hidden)]
    fn of(number: f64) -> Self;
    #[doc(hidden)]
    fn number(self) -> Result<f64, Refusal>;
}

macro_rules! attribute_values {
    ($($ty:ty, |$number:ident| $of:expr, |$value:ident| $into:expr;)*) => {
        $(impl AttributeValue for $ty {
            fn of($number: f64) -> $ty {
                $of
            }
            fn number(self) -> Result<f64, Refusal> {
                let $value = self;
                Ok($into)
            }
        })*
    };
}

attribute_values! {
    i64, |number| number as i64, |value| value as f64;
    f64, |number| number, |value| value;
    bool, |number| number != 0.0, |value| f64::from(u8::from(value));
    Time, |number| Time(number as i64), |value| value.0 as f64;
    Object, |number| Object(number as u32), |value| f64::from(value.0);
    Class, |number| Class(number as u32), |value| f64::from(value.0);
    Table, |number| Table(number as u32), |value| f64::from(value.0);
    List, |number| List(Table(number as u32)), |value| f64::from(value.0.0);
    Length, |number| Length(number), |value| value.0;
    Speed, |number| Speed(number), |value| value.0;
    Share, |number| Share(number), |value| value.0;
    Angle, |number| Angle(number), |value| value.0;
}

impl AttributeValue for String {
    fn of(number: f64) -> String {
        sys::attribute_text(number as i32).unwrap_or_default()
    }
    fn number(self) -> Result<f64, Refusal> {
        let value = sys::text_value(&self);
        if value >= 0 { Ok(f64::from(value)) } else { Err(Refusal(sys::refusal())) }
    }
}

/// A parameter's type, read from the hook's values.
pub trait Param: Sized {
    fn read(index: i32) -> Self;
}

/// The old and new value of the attribute an observer's row observes, which the call gives: a
/// function taking one can be an observer's, on any row whose attribute has the type `T`
/// (`Change<Bool>` for a yes/no state such as `failed`, `Change<State>` for `state`,
/// `Change<Int>` for `mus`, `Change<Time>` for `process_time`, an MU attribute's declared type).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Default)]
pub struct Change<T> {
    pub old: T,
    pub new: T,
}

/// A type an observed attribute's value can have, in a `Change<T>`.
pub trait Changes: Sized {
    #[doc(hidden)]
    fn read(new: bool) -> Self;
}

impl Changes for i64 {
    fn read(new: bool) -> i64 {
        sys::change_int(new as i32)
    }
}
impl Changes for f64 {
    fn read(new: bool) -> f64 {
        sys::change_float(new as i32)
    }
}
impl Changes for bool {
    fn read(new: bool) -> bool {
        sys::change_int(new as i32) != 0
    }
}
impl Changes for Time {
    fn read(new: bool) -> Time {
        Time(sys::change_int(new as i32))
    }
}
impl Changes for String {
    fn read(new: bool) -> String {
        sys::change_text(new as i32)
    }
}
impl Changes for Object {
    fn read(new: bool) -> Object {
        Object(sys::change_int(new as i32) as u32)
    }
}
impl Changes for State {
    fn read(new: bool) -> State {
        State::of(sys::change_int(new as i32) as i32)
    }
}

macro_rules! measured {
    ($($name:ident)*) => {
        $(impl Changes for $name {
            fn read(new: bool) -> $name {
                $name(sys::change_float(new as i32))
            }
        }
        impl Param for $name {
            fn read(index: i32) -> $name {
                $name(sys::param_float(index))
            }
        })*
    };
}

measured!(Length Speed Share Angle);

impl<T: Changes> Param for Change<T> {
    fn read(_index: i32) -> Change<T> {
        Change { old: T::read(false), new: T::read(true) }
    }
}

impl Param for i64 {
    fn read(index: i32) -> i64 {
        sys::param_int(index)
    }
}
impl Param for f64 {
    fn read(index: i32) -> f64 {
        sys::param_float(index)
    }
}
impl Param for bool {
    fn read(index: i32) -> bool {
        sys::param_int(index) != 0
    }
}
impl Param for Time {
    fn read(index: i32) -> Time {
        Time(sys::param_int(index))
    }
}
impl Param for Object {
    fn read(index: i32) -> Object {
        Object(sys::param_int(index) as u32)
    }
}
impl Param for String {
    fn read(index: i32) -> String {
        sys::param_text(index)
    }
}

#[doc(hidden)]
pub fn __run(kind: i32, object: i32, mu: i32, extra: i32, body: impl FnOnce(Call) -> i32) -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static HOOKED: AtomicBool = AtomicBool::new(false);
        if !HOOKED.swap(true, Ordering::Relaxed) {
            std::panic::set_hook(Box::new(|info| {
                let message = match info.payload().downcast_ref::<&str>() {
                    Some(text) => text.to_string(),
                    None => info.payload().downcast_ref::<String>().cloned().unwrap_or_else(|| info.to_string()),
                };
                let at = info.location().map(|at| format!(" at {}:{}", at.file(), at.line())).unwrap_or_default();
                sys::fail(&format!("{message}{at}"));
            }));
        }
    }
    body(Call::decode(kind, object, mu, extra))
}

/// `call` and `gives` as one text, `N` bytes long.
#[doc(hidden)]
pub const fn __declaration<const N: usize>(call: &str, gives: &str, end: &str) -> [u8; N] {
    let parts = [call.as_bytes(), gives.as_bytes(), end.as_bytes()];
    let mut out = [0u8; N];
    let (mut part, mut at) = (0, 0);
    while part < parts.len() {
        let mut i = 0;
        while i < parts[part].len() {
            out[at] = parts[part][i];
            at += 1;
            i += 1;
        }
        part += 1;
    }
    out
}

#[doc(hidden)]
pub const fn __text(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("made of texts"),
    }
}

/// Writes hook functions. Each is `fn name(call: Call, param: Type, …) -> R`, its parameters of
/// the types `Int`, `Float`, `Bool`, `Time`, `Length`, `Speed`, `Share`, `Angle`, `Object` or
/// `String`, written by those names, and `R` an [`Answer`], `()`, one of those types but `String`,
/// or a `Result` of any. What it gives back says where a model can name it: a distribution needs an
/// `Answer`, a process time by code a `Time`. A model's hook names it with values for its
/// parameters by name, which crabsim checks before the run. An observer's function also takes
/// one [`Change`] of the observed attribute's type, any of those or `State`, `Change<Bool>` for
/// one, which the call gives rather than the model.
///
/// Each function is exported for crabsim, declared with its parameters and what it gives back in
/// the module, and also a
/// module of the same name holding its `SIGNATURE`, to register it natively:
/// `NativeModule::new("routing").function(every_nth::SIGNATURE, every_nth)`.
#[macro_export]
macro_rules! hook {
    (@gives) => { <() as $crate::IntoAnswer>::GIVES };
    (@gives $ret:ty) => { <$ret as $crate::IntoAnswer>::GIVES };
    (@call $kind:ident, $object:ident, $mu:ident, $extra:ident, $call:ident $(, $param:ident : $ty:ident $(<$arg:ident>)?)* $(-> $ret:ty)? $body:block) => {{
        #[allow(unused_variables)]
        fn body($call: $crate::Call $(, $param: $ty $(<$arg>)?)*) $(-> $ret)? $body
        $crate::__run($kind, $object, $mu, $extra, |call| {
            let mut _index = 0;
            $(let $param = <$ty $(<$arg>)? as $crate::Param>::read({ _index += 1; _index - 1 });)*
            $crate::IntoAnswer::into_answer(body(call $(, $param)*))
        })
    }};
    ($( $(#[$meta:meta])* fn $name:ident($call:ident : Call $(, $param:ident : $ty:ident $(<$arg:ident>)?)* $(,)?) $(-> $ret:ty)? $body:block )*) => {
        $(
            #[allow(non_snake_case, dead_code)]
            pub mod $name {
                #[allow(unused_imports)]
                use super::*;
                const CALL: &str = concat!(stringify!($name), "(", $(stringify!($param), ":", stringify!($ty), $("<", stringify!($arg), ">",)? ",",)* ")->");
                const GIVES: &str = $crate::hook!(@gives $($ret)?);
                /// What crabsim reads of the function: its name, parameters and what it gives
                /// back.
                pub const SIGNATURE: &str = $crate::__text(&$crate::__declaration::<{ CALL.len() + GIVES.len() }>(CALL, GIVES, ""));
            }

            #[cfg(target_arch = "wasm32")]
            const _: () = {
                const LENGTH: usize = "1.6|".len() + $name::SIGNATURE.len() + 1;
                #[unsafe(link_section = "crabsim-functions")]
                #[used]
                static DECLARED: [u8; LENGTH] = $crate::__declaration::<LENGTH>("1.6|", $name::SIGNATURE, "\n");
            };

            $(#[$meta])*
            #[cfg(target_arch = "wasm32")]
            #[unsafe(export_name = concat!("crabsim:", stringify!($name)))]
            pub extern "C" fn $name(kind: i32, object: i32, mu: i32, extra: i32) -> i32 {
                $crate::hook!(@call kind, object, mu, extra, $call $(, $param: $ty $(<$arg>)?)* $(-> $ret)? $body)
            }

            // Natively a Rust function, so a panic unwinds to crabsim, which reports it.
            $(#[$meta])*
            #[cfg(not(target_arch = "wasm32"))]
            pub fn $name(kind: i32, object: i32, mu: i32, extra: i32) -> i32 {
                $crate::hook!(@call kind, object, mu, extra, $call $(, $param: $ty $(<$arg>)?)* $(-> $ret)? $body)
            }
        )*
    };
}

/// Native mode: the module's functions registered for crabsim to call in the user's own process.
#[cfg(not(target_arch = "wasm32"))]
pub mod native {
    pub use crabsim_code::native::NativeModule;
    pub use crabsim_code::{Code, Library, Options};

    /// A native module of hook functions written with `hook!`:
    /// `native_module!("routing", [every_nth, shortest_queue])`.
    #[macro_export]
    macro_rules! native_module {
        ($module:expr, [$($($segment:ident)::+),* $(,)?]) => {{
            let module = $crate::native::NativeModule::new($module);
            $(let module = module.function($($segment)::+::SIGNATURE, $($segment)::+);)*
            module
        }};
    }
}
