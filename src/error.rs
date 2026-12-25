use crate::report::Occurrence;
use crate::time::SimTime;
use std::fmt;

#[derive(Debug)]
pub struct InitError;

#[derive(Debug)]
pub struct RunTimeError;

#[derive(Debug)]
pub enum MaterialflowError {
    EntranceDenied,
    NoMU,
}

/// Why a simulation run refused a control or could not continue.
#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    AlreadyInitialised,
    NotInitialised,
    EventInThePast,
    UnknownObject(u32),
    /// Only a Station can do what was asked, such as change its process time.
    NotAStation(u32),
    /// The object has no such attribute of its own (ADR 0044).
    NoAttribute { object: u32, attribute: crate::attributes::AttributeId },
    /// An attribute can't take this value: it isn't a finite number, or the run has added too many
    /// texts (`crate::attributes::ADDED_TEXTS_LIMIT`).
    BadValue { object: u32, attribute: crate::attributes::AttributeId },
    ObjectFailed { object_id: u32, time: SimTime },
    /// Too many events in a row happened without simulation time moving.
    ZeroTimeLoop { time: SimTime },
    /// The run was asked to go beyond the latest time an MU can hold as its departure, about
    /// 8,900 years (ADR 0027).
    BeyondTimeLimit { time: SimTime },
    /// User code failed, or answered something the run can't do (ADR 0029). Boxed, since every
    /// event returns a `Result` with this in it, and that must stay small.
    Hook(Box<HookFailure>),
    /// Not a failure: the run stopped after an event that called user code at a breakpoint
    /// (`SimulationRun::set_breakpoints`), with that event and its calls done, and advancing
    /// again goes on from there. Only a run given breakpoints stops so.
    Breakpoint(Box<crate::hooks::BreakHit>),
    /// An Assembly station was to load more parts onto its main MU than the MU's class has places
    /// for (ADR 0036): a count read from an attribute that turned out too big, or a main MU of a
    /// class that can't carry them.
    LoadTooBig {
        carrier: u32,
        station: u32,
        needed: u32,
        free: u32,
        time: SimTime,
    },
    /// A line read a table's cell that has no value (ADR 0044), which only the run could know.
    /// Boxed, as `Hook` is.
    MissingCell(Box<crate::tables::MissingCell>),
    /// Code appended more rows to a table than its row limit.
    TableFull(Box<crate::tables::TableFull>),
    /// A change of a table by hand couldn't be made (`SimulationRun::edit_table`), and why.
    TableEdit(String),
}

/// Which call of user code failed, when, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct HookFailure {
    pub call: crate::hooks::HookCall,
    pub time: SimTime,
    pub message: String,
}

impl RunError {
    pub(crate) fn hook(call: &crate::hooks::HookCall, time: SimTime, message: String) -> RunError {
        RunError::Hook(Box::new(HookFailure { call: call.clone(), time, message }))
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::AlreadyInitialised => write!(f, "the simulation run is already initialised; reset it first"),
            RunError::NotInitialised => write!(f, "the simulation run has not been initialised"),
            RunError::EventInThePast => write!(f, "an event cannot be scheduled before the current simulation time"),
            RunError::UnknownObject(id) => write!(f, "an event names object {id}, which is not in the model"),
            RunError::NotAStation(id) => write!(f, "object {id} is not a Station, and only a Station can do this"),
            RunError::NoAttribute { object, attribute } => write!(f, "object {object} has no attribute {attribute} of its own"),
            RunError::BadValue { object, attribute } => write!(f, "object {object}'s attribute {attribute} can't take this value"),
            RunError::ObjectFailed { object_id, time } => {
                write!(f, "object {object_id} could not handle an event at {:.3}s", time.as_secs_f64())
            }
            RunError::Breakpoint(hit) => write!(f, "stopped at a breakpoint at {}", crate::time::format_time(hit.time)),
            RunError::ZeroTimeLoop { time } => {
                write!(f, "simulation time is stuck at {:.3}s: events keep happening without it advancing", time.as_secs_f64())
            }
            RunError::Hook(failure) => {
                write!(f, "user code failed at {} in {}: {}", crate::time::format_time_exact(failure.time), crate::hooks::describe(&failure.call), failure.message)
            }
            RunError::LoadTooBig { carrier, station, needed, free, time } => write!(
                f,
                "at {} object {station} was to load {needed} parts onto MU {carrier}, which has room for {free} more: its MU class's capacity is too small for the parts the station loads",
                crate::time::format_time_exact(*time)
            ),
            RunError::MissingCell(missing) => missing.fmt(f),
            RunError::TableFull(full) => full.fmt(f),
            RunError::TableEdit(why) => f.write_str(why),
            RunError::BeyondTimeLimit { time } => write!(
                f,
                "a run can't go beyond {} (about 8,900 years), the latest time an MU can hold as when it left its Source, and was asked to reach {}",
                crate::time::format_time(crate::flows::TIME_LIMIT),
                crate::time::format_time(*time)
            ),
        }
    }
}

impl std::error::Error for RunError {}

/// An advance that ended in an error, with everything it recorded before the error, so that
/// no caller loses what happened.
#[derive(Debug, Clone, PartialEq)]
pub struct AdvanceFailure {
    pub error: RunError,
    pub occurrences: Vec<Occurrence>,
}

impl fmt::Display for AdvanceFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for AdvanceFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}
