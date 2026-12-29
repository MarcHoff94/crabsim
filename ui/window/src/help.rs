//! What each state means, for the inspector's help on an object: the states its type can be in,
//! crabsim's own meaning of each, worded from GLOSSARY.md, and beside it the model's own note, if
//! the class or instance has one. A note never replaces the meaning, so what crabsim measures as
//! Blocked stays clear whatever a model says about it. Plain Rust, tested without a window.

use crabsim::ObjectKind;
use crabsim_model::State;
use serde_json::Value;

/// One state as the help shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct StateHelp {
    pub state: State,
    /// What crabsim means by it, for this type of object.
    pub meaning: &'static str,
    /// The model's own note on it, from `state_notes`.
    pub note: Option<String>,
}

/// The built-in class a kind of object is, as model files name it.
pub fn built_in(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Source => "Source",
        ObjectKind::Station => "Station",
        ObjectKind::Buffer => "Buffer",
        ObjectKind::Drain => "Drain",
        ObjectKind::Conveyor => "Conveyor",
        ObjectKind::CrossConveyor => "CrossConveyor",
        ObjectKind::Table => "Table",
    }
}

/// The kind of object the engine reports a built-in class as: an Indexing table, an Assembly
/// station and a Disassembly station run as Stations. `None` for a name that isn't an object's
/// built-in class.
pub fn kind_of(built_in: &str) -> Option<ObjectKind> {
    match built_in {
        "Source" => Some(ObjectKind::Source),
        "Station" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation" => Some(ObjectKind::Station),
        "Buffer" => Some(ObjectKind::Buffer),
        "Drain" => Some(ObjectKind::Drain),
        "Conveyor" => Some(ObjectKind::Conveyor),
        "CrossConveyor" => Some(ObjectKind::CrossConveyor),
        "Table" | "List" | "Order list" => Some(ObjectKind::Table),
        _ => None,
    }
}

/// What an object of the built-in class `built_in` is, in a sentence or two worded from
/// GLOSSARY.md, for the ? in its window's title (spec issue 297, PR 7). The engine's kind isn't
/// enough: it reports an Indexing table, an Assembly station and a Disassembly station as Stations.
pub fn about(built_in: &str) -> &'static str {
    match built_in {
        "Source" => "A Source creates MUs and offers each to its successors. It is blocked while none can take the MU it holds.",
        "Buffer" => "A Buffer holds MUs without working on them, for a dwelling time if it has one, up to its capacity. It passes them on one at a time, chosen by its exit strategy.",
        "Drain" => "A Drain takes MUs out of the model, each with everything it carries. Its throughput is what most results are measured by.",
        "Conveyor" => "A Conveyor carries MUs along its path from its start to its end, as many as fit along its length. An MU stops when the one ahead of it stops.",
        "CrossConveyor" => "A Cross conveyor routes MUs, one at a time, out by the side that lists their next destination. Any other MU passes straight across.",
        "IndexingTable" => "An Indexing table's places move on together, as a rotary table's do: MUs are loaded at its load place, worked at each place and unloaded at its unload place. It is one machine, so a failure stops all of it.",
        "AssemblyStation" => "An Assembly station loads parts onto a main MU, which then leaves carrying them. While parts are missing it holds the main MU, Waiting for parts.",
        "DisassemblyStation" => "A Disassembly station takes MUs off a carrier and sends each to an exit by its number. The parts leave first and the carrier last.",
        "Table" => "A Table holds rows of typed columns, such as each product's time on each Station. Rules, process times and code read a cell by its column and its row, and MUs never enter it.",
        "List" => "A List holds values of one type, one after another. Rules, process times and code read one by its place, and MUs never enter it.",
        "Order list" => "An Order list holds orders: how many MUs of which class, and from when. A Source whose `orders` names one makes their MUs, order after order.",
        _ => "A Station works on MUs for a process time. It is one machine, even when its capacity lets it work on several MUs at once.",
    }
}

/// How a built-in class is written in words, as the glossary names it: "Disassembly station" for
/// `DisassemblyStation`.
pub fn in_words(built_in: &str) -> &str {
    match built_in {
        "CrossConveyor" => "Cross conveyor",
        "IndexingTable" => "Indexing table",
        "AssemblyStation" => "Assembly station",
        "DisassemblyStation" => "Disassembly station",
        other => other,
    }
}

/// What an object window says it is, under its name: its class by its own name, and when that is a class of the
/// model's own, the built-in class it is made from, such as "Trim unload station, Disassembly
/// station". `built_in` is `None` while the class's chain isn't sound.
pub fn what_it_is(class: &str, built_in: Option<&str>) -> String {
    match built_in {
        Some(built_in) if built_in != class => format!("{}, {}", crabsim_model::own_name(class), in_words(built_in)),
        Some(built_in) => in_words(built_in).to_string(),
        None => crabsim_model::own_name(class).to_string(),
    }
}

/// Every state an object of the built-in class `built_in` can be in, in a fixed order, with what
/// it means and the note from `notes`, the instance's `state_notes` as a model file writes them.
pub fn states(built_in: &str, notes: Option<&Value>) -> Vec<StateHelp> {
    let kind = kind_of(built_in).unwrap_or(ObjectKind::Station);
    State::of(built_in)
        .iter()
        .map(|&state| StateHelp {
            state,
            meaning: meaning(kind, state),
            note: notes.and_then(|notes| notes.get(state.name())).and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

/// What crabsim means by `state` for an object of `kind`.
pub fn meaning(kind: ObjectKind, state: State) -> &'static str {
    match (kind, state) {
        (ObjectKind::Source, State::Busy) => "Making its next MU: waiting out its interval before offering it on.",
        (ObjectKind::Source, State::Blocked) => "Holding an MU that is ready to leave, but no successor can take it.",
        (ObjectKind::Buffer, State::Blocked) => "Holding an MU that may leave, but no successor can take it.",
        (ObjectKind::Buffer, State::Idle) => "Empty, waiting for an MU.",
        (_, State::Holding) => "Holding at least one MU, none of which is kept from leaving: each is still in its dwelling time.",
        (ObjectKind::Drain, State::Idle) => "Ready to take MUs out of the model. It takes each one at once, so it is idle unless interrupted.",
        (ObjectKind::Source, State::Failed) => "Interrupted by a random failure until its repair is done. Its interval waits, so its next MU comes later.",
        (ObjectKind::Source, State::Stopped) => "Stopped by hand, until someone ends it. Its interval waits. It counts as a failure in the statistics.",
        (ObjectKind::Source, State::Paused) => "Paused until someone resumes it. Its interval waits, so its next MU comes later.",
        (ObjectKind::Buffer, State::Failed) => "Interrupted by a random failure until its repair is done. It takes and releases no MU.",
        (ObjectKind::Buffer, State::Stopped) => "Stopped by hand, until someone ends it. It takes and releases no MU. It counts as a failure in the statistics.",
        (ObjectKind::Buffer, State::Paused) => "Paused until someone resumes it. It takes and releases no MU.",
        (ObjectKind::Drain, State::Failed) => "Interrupted by a random failure until its repair is done. It takes no MU, so what feeds it waits.",
        (ObjectKind::Drain, State::Stopped) => "Stopped by hand, until someone ends it. It takes no MU. It counts as a failure in the statistics.",
        (ObjectKind::Drain, State::Paused) => "Paused until someone resumes it. It takes no MU, so what feeds it waits.",
        (ObjectKind::Conveyor, State::Busy) => "Moving at least one MU along its path. Its statistics split this in three: full while its start is taken so that no MU could enter, with room at its start, and partly blocked while the MU at its end waits for a successor and others still move.",
        (ObjectKind::Conveyor, State::Blocked) => "Holding MUs, none of which moves: the one at its end waits for a successor to take it, and the rest have closed up behind it.",
        (ObjectKind::Conveyor, State::Idle) => "Empty: no MU is on it.",
        (ObjectKind::Conveyor, State::Failed) => "Interrupted by a random failure until its repair is done. Every MU on it stands, and it takes and passes on none.",
        (ObjectKind::Conveyor, State::Stopped) => "Stopped by hand, until someone ends it. Every MU on it stands, and it takes and passes on none. It counts as a failure in the statistics.",
        (ObjectKind::Conveyor, State::Paused) => "Paused until someone resumes it. Every MU on it stands, and it takes and passes on none.",
        (ObjectKind::CrossConveyor, State::Busy) => "An MU is crossing it, standing at its centre for the switch time to turn, or it is releasing after a turned MU: it holds one MU at a time, so none other can enter.",
        (ObjectKind::CrossConveyor, State::Blocked) => "Its MU stands at the side it leaves by, waiting for what is there to take it, or the rear of an MU it handed over stands on it, held up by what comes after.",
        (ObjectKind::CrossConveyor, State::Idle) => "Empty: no MU is on it or partly over it, and it is ready for the next.",
        (ObjectKind::CrossConveyor, State::Failed) => "Interrupted by a random failure until its repair is done. Its MU stands, its switch time and release time wait, and it takes and passes on none.",
        (ObjectKind::CrossConveyor, State::Stopped) => "Stopped by hand, until someone ends it. Its MU stands, its switch time and release time wait, and it takes and passes on none. It counts as a failure in the statistics.",
        (ObjectKind::CrossConveyor, State::Paused) => "Paused until someone resumes it. Its MU stands, its switch time and release time wait, and it takes and passes on none.",
        (_, State::Receiving) => "A place is taken for an MU a conveyor or a Station unloading is handing over, until the MU arrives, and nothing else is going on. Once begun, the MU always arrives, even if it is interrupted meanwhile.",
        (_, State::Loading) => "Taking the MU it was handed in, for its load time, before working on it. An interruption makes the loading wait.",
        (_, State::Unloading) => "Handing its finished MU over to the successor that took it, for its unload time, that successor receiving it meanwhile. Once begun, it always finishes, even if it is interrupted meanwhile.",
        (_, State::WaitingForParts) => "An Assembly station holding its main MU while the parts it loads onto it haven't all come yet. The statistics count it as idle.",
        (_, State::Busy) => "Working on an MU.",
        (_, State::Blocked) => "Holding an MU whose work is done, but no successor can take it.",
        (_, State::Idle) => "Not busy, blocked or interrupted: waiting for an MU to arrive.",
        (_, State::Failed) => "Interrupted by a random failure until its repair is done. The work on its MU waits.",
        (_, State::Stopped) => "Stopped by hand, until someone ends it. The work on its MU waits. It counts as a failure in the statistics.",
        (_, State::Paused) => "Paused until someone resumes it. The work on its MU waits.",
    }
}
