//! Which MUs an object takes (ADR 0030): a limit an expectation puts on the classes or current
//! steps of the MUs entering an object, such as "Mill only works MUs whose current step is
//! Welding or Deburr". A check, never a constraint: the run counts the MUs that broke it and
//! keeps the first, and routing stays as it is.
//!
//! A run is told which objects to watch (`SimulationRun::watch`), and only runs that judge
//! expectations are: checks of scenarios, experiments and the CLI's headless run, not the window's live
//! session. The check is folded into the one every move already makes for recording and user
//! code (`EventContext::moved`), so a run that watches nothing pays nothing.
//!
//! A watch can also only count the MUs of some classes entering its object (`Watched::Count`), as
//! a "needed" line reads the mix reaching its Stations (spec issue 255), or compare each MU's
//! attribute or load with a value (`Watched::Attribute`, `Watched::Load`, ADR 0036).

use crate::attributes::AttributeId;
use crate::flows::{DestinationId, MoveableUnit, MuKindId, NO_DESTINATION};
use crate::rules::{Compare, MuFacts};
use crate::time::SimTime;
use std::sync::Arc;

/// What a watch checks of each MU entering its object.
#[derive(Debug, Clone, PartialEq)]
pub enum Watched {
    /// The MU's class, by its kind: every kind a listed class stands for.
    Class(Vec<MuKindId>),
    /// The MU's current step, its next destination as it enters: every destination a listed class
    /// or instance stands for. An MU without a step breaks it, whether `inside` or not.
    Step(Vec<DestinationId>),
    /// How the MU lies as it enters (ADR 0034): crosswise, having turned at a cross conveyor and
    /// come off a conveyor so, or lengthwise. `inside` with `true` means crosswise.
    Crosswise,
    /// Counts the MUs of these kinds entering, never a limit: its breaks are the MUs counted, and
    /// with no kinds listed, every MU entering (spec issue 255, the "needed" line's mix).
    Count(Vec<MuKindId>),
    /// The MU's value of an attribute, compared with `value` (ADR 0036): an MU whose class lacks
    /// the attribute isn't judged. `inside` isn't read.
    Attribute { attribute: AttributeId, compare: Compare, value: f64 },
    /// How many MUs the MU carries as it enters, of these kinds or of any with none listed,
    /// compared with `value` (ADR 0036): those on it, not what they carry in turn. `inside` isn't
    /// read.
    Load { kinds: Vec<MuKindId>, compare: Compare, value: f64 },
}

/// One limit on the MUs entering one object.
#[derive(Debug, Clone, PartialEq)]
pub struct Watch {
    pub object: u32,
    pub watched: Watched,
    /// Each MU must be one of them (`in`), or with `false` none of them (`not in`).
    pub inside: bool,
}

impl Watch {
    /// Whether the MU, whose current step is `step`, lying crosswise or not, with its values and
    /// load in `facts`, meets it.
    fn met_by(&self, mu: &MoveableUnit, step: DestinationId, crosswise: bool, facts: MuFacts<'_>) -> bool {
        match &self.watched {
            Watched::Class(kinds) => kinds.contains(&mu.kind()) == self.inside,
            Watched::Step(destinations) => step != NO_DESTINATION && destinations.contains(&step) == self.inside,
            Watched::Crosswise => crosswise == self.inside,
            Watched::Count(kinds) => !kinds.is_empty() && !kinds.contains(&mu.kind()),
            Watched::Attribute { attribute, compare, value } => facts.values.and_then(|values| values.get(mu.id, *attribute)).is_none_or(|has| compare.holds(has, *value)),
            Watched::Load { kinds, compare, value } => compare.holds(f64::from(facts.load_count(mu.id, kinds)), *value),
        }
    }
}

/// The first MU that broke a watch, as it entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Break {
    pub time: SimTime,
    pub object: u32,
    pub mu: u32,
    pub kind: MuKindId,
    /// Its current step, or `NO_DESTINATION` without one.
    pub step: DestinationId,
}

/// What one watch has seen since statistics began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WatchState {
    /// How many MUs broke it.
    pub breaks: u64,
    pub first: Option<Break>,
}

/// A run's watches as its context keeps them: the list, where each object's are, and what each
/// has seen. A checkpoint clones it with the context.
#[derive(Debug, Clone)]
pub(crate) struct Watching {
    watches: Arc<[Watch]>,
    /// Each watch's place in the list, sorted by its object.
    by_object: Arc<[(u32, usize)]>,
    states: Vec<WatchState>,
}

impl Watching {
    pub(crate) fn new(watches: Vec<Watch>) -> Watching {
        let mut by_object: Vec<(u32, usize)> = watches.iter().enumerate().map(|(at, watch)| (watch.object, at)).collect();
        by_object.sort_unstable();
        let states = vec![WatchState::default(); watches.len()];
        Watching { watches: watches.into(), by_object: by_object.into(), states }
    }

    /// The same watches, having seen nothing yet.
    pub(crate) fn fresh(&self) -> Watching {
        Watching { watches: Arc::clone(&self.watches), by_object: Arc::clone(&self.by_object), states: vec![WatchState::default(); self.watches.len()] }
    }

    /// Checks the MU entering `object` at `time` against the object's watches.
    pub(crate) fn check(&mut self, mu: &MoveableUnit, object: u32, step: DestinationId, crosswise: bool, time: SimTime, facts: MuFacts<'_>) {
        let from = self.by_object.partition_point(|&(watched, _)| watched < object);
        for &(watched, at) in &self.by_object[from..] {
            if watched != object {
                break;
            }
            if !self.watches[at].met_by(mu, step, crosswise, facts) {
                let state = &mut self.states[at];
                state.breaks += 1;
                state.first.get_or_insert(Break { time, object, mu: mu.id, kind: mu.kind(), step });
            }
        }
    }

    /// Forgets what the watches saw, as statistics start afresh after a warm-up.
    pub(crate) fn clear(&mut self) {
        self.states.iter_mut().for_each(|state| *state = WatchState::default());
    }

    pub(crate) fn states(&self) -> &[WatchState] {
        &self.states
    }
}
