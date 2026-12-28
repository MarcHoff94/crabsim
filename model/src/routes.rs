//! Routes for one MU class (spec issue 253, PR 3): which of each instance's exits MUs of a class
//! can take, as far as the model settles it without a run. A distribution's line whose conditions
//! are about the MU's class, its current step from its work plan or its next destination is
//! settled by the model, and rules exits out when it never holds or always holds first; a line
//! about the time of day, another object's state or a figure stays open, and the exits it leads
//! to depend on the run. User code's distribution depends on the run alike.
//!
//! The MU's step is followed from a Source's work plan as it reaches each step's objects. An
//! instance reached with different steps by different routes lets through what any of them does.

use crate::rules::{Act, Cond, Line};
use crate::{DistributionStrategy, Model, WorkStep};
use std::collections::{BTreeMap, VecDeque};

/// An exit MUs of the class can take: settled by the model, or only when the run's state lets the
/// lines that lead there hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassExit {
    /// The successor, by its index among the instances.
    pub to: usize,
    /// The lines, as written, whose holding depends on the run: empty when the model settles it.
    /// `code` for user code's distribution.
    pub depends_on_run: Vec<String>,
}

/// Whether a condition, or a line's conditions, hold for the MU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Truth {
    True,
    False,
    /// Only the run tells: the time of day, a state or a figure.
    Run,
    /// The model would tell, but the MU's step isn't known, as for a route not starting at a Source.
    Unsure,
}

impl Truth {
    fn and(self, other: Truth) -> Truth {
        use Truth::*;
        match (self, other) {
            (False, _) | (_, False) => False,
            (Run, _) | (_, Run) => Run,
            (Unsure, _) | (_, Unsure) => Unsure,
            _ => True,
        }
    }

    fn or(self, other: Truth) -> Truth {
        use Truth::*;
        match (self, other) {
            (True, _) | (_, True) => True,
            (Run, _) | (_, Run) => Run,
            (Unsure, _) | (_, Unsure) => Unsure,
            _ => False,
        }
    }
}

/// The MU's step at an object: known, with its place in the plan (past its end, no step), or not.
type Step = Option<usize>;

/// What every class's exits are worked out from, looked up in the model once for all of them.
pub(crate) struct Ways<'m> {
    index_of: BTreeMap<&'m str, usize>,
    /// Each instance's successors, in exit order.
    successors: Vec<Vec<usize>>,
    distributions: Vec<Option<DistributionStrategy>>,
}

impl Model {
    /// Each instance's exits MUs of `mu_class` can take, starting at the instance `from`: by index,
    /// in exit order, those ruled out left out. A Source's work plan gives the MU's step, followed
    /// as it reaches each step's objects; from anywhere else the step is unknown, and lines about
    /// it rule nothing out. Instances the MUs can't reach from `from` keep every exit.
    pub fn exits_for_class(&self, mu_class: &str, from: usize) -> Vec<Vec<ClassExit>> {
        // The Source's plan, for the MUs it makes.
        let plan = self.makes(from).into_iter().find(|made| made.class == mu_class).map(|made| made.plan);
        self.exits_along(&self.ways(), mu_class, from, plan.as_deref())
    }

    /// The model's ways, for `exits_along`.
    pub(crate) fn ways(&self) -> Ways<'_> {
        let index_of: BTreeMap<&str, usize> = self.instances.iter().enumerate().map(|(index, instance)| (instance.name.as_str(), index)).collect();
        let mut out: Vec<Vec<&crate::Connection>> = vec![Vec::new(); self.instances.len()];
        for connection in &self.connections {
            if let Some(&from) = index_of.get(connection.from.as_str()) {
                out[from].push(connection);
            }
        }
        let successors = out
            .into_iter()
            .map(|mut out| {
                out.sort_by_key(|connection| connection.exit);
                out.into_iter().filter_map(|connection| index_of.get(connection.to.as_str()).copied()).collect()
            })
            .collect();
        let distributions = (0..self.instances.len()).map(|at| self.resolve(at).and_then(|resolved| resolved.attributes.distribution)).collect();
        Ways { index_of, successors, distributions }
    }

    /// `exits_for_class` for MUs with this work plan, `None` for one that isn't known.
    pub(crate) fn exits_along(&self, ways: &Ways<'_>, mu_class: &str, from: usize, plan: Option<&[WorkStep]>) -> Vec<Vec<ClassExit>> {
        let count = self.instances.len();
        let successors = &ways.successors;
        let members: Vec<Vec<usize>> = plan.iter().copied().flatten().map(|step| self.destination_members(&step.at).unwrap_or_default()).collect();
        // Every exit, as without a class, for what the MUs never reach.
        let mut exits: Vec<Option<BTreeMap<usize, Vec<String>>>> = vec![None; count];
        let start: Step = plan.map(|_| 0);
        let mut seen = std::collections::HashSet::new();
        let mut queue = VecDeque::from([(from, start)]);
        seen.insert((from, start));
        while let Some((at, step)) = queue.pop_front() {
            let step_name = |step: Step| -> Option<Option<&str>> { step.map(|k| plan.and_then(|plan| plan.get(k)).map(|step| step.at.as_str())) };
            let found = self.exits_at(ways, at, mu_class, step_name(step));
            let into = exits[at].get_or_insert_with(BTreeMap::new);
            for (to, lines) in found {
                match into.get_mut(&to) {
                    // Settled anywhere is settled.
                    Some(known) if known.is_empty() => {}
                    Some(known) => {
                        if lines.is_empty() {
                            known.clear();
                        } else {
                            for line in lines {
                                if !known.contains(&line) {
                                    known.push(line);
                                }
                            }
                        }
                    }
                    None => {
                        into.insert(to, lines);
                    }
                }
                // Reaching its step's objects moves the MU on to its next step.
                let next = match step {
                    Some(k) if members.get(k).is_some_and(|members| members.contains(&to)) => Some(k + 1),
                    other => other,
                };
                if seen.insert((to, next)) {
                    queue.push_back((to, next));
                }
            }
        }
        (0..count)
            .map(|at| match &exits[at] {
                Some(found) => successors[at].iter().filter_map(|to| found.get(to).map(|lines| ClassExit { to: *to, depends_on_run: lines.clone() })).collect(),
                None => successors[at].iter().map(|&to| ClassExit { to, depends_on_run: Vec::new() }).collect(),
            })
            .collect()
    }

    /// The exits of the instance at `at` an MU of `class` can take, its step `None` when unknown
    /// and `Some(None)` past its plan's end, each with the lines it depends on the run through.
    fn exits_at(&self, ways: &Ways<'_>, at: usize, class: &str, step: Option<Option<&str>>) -> Vec<(usize, Vec<String>)> {
        let successors = &ways.successors[at];
        let all = || successors.iter().map(|&to| (to, Vec::new())).collect::<Vec<_>>();
        let rules = match &ways.distributions[at] {
            Some(DistributionStrategy::Rules(rules)) => rules,
            Some(DistributionStrategy::Code(_)) => return successors.iter().map(|&to| (to, vec!["code".to_string()])).collect(),
            _ => return all(),
        };
        let named = |names: &[String]| -> Vec<usize> {
            if names.is_empty() {
                return successors.to_vec();
            }
            names.iter().filter_map(|name| ways.index_of.get(name.as_str()).copied()).filter(|to| successors.contains(to)).collect()
        };
        // What each line on the run leads to when it is the first that holds, and last what the
        // lines settled by the model lead to when none of those holds.
        let mut outcomes: Vec<(Option<&String>, Vec<usize>)> = Vec::new();
        let mut otherwise: Vec<usize> = Vec::new();
        let mut settled = false;
        for text in &rules.lines {
            let Ok(line) = Line::parse(text) else { continue };
            let truth = self.line_truth(&line, class, step);
            if truth == Truth::False {
                continue;
            }
            let exits = match &line.then {
                Act::To(name) => named(std::slice::from_ref(name)),
                Act::Best { of, .. } => named(of),
                Act::RoundRobin { among } | Act::Weighted { among } => named(among),
                Act::Default => successors.to_vec(),
            };
            match truth {
                Truth::Run => outcomes.push((Some(text), exits)),
                // It may hold or not, as far as the model tells: its exits stay possible.
                Truth::Unsure => otherwise.extend(exits),
                _ => {
                    otherwise.extend(exits);
                    settled = true;
                    break;
                }
            }
        }
        // No line holds for certain: the object's own strategy decides when none does.
        if !settled {
            otherwise.extend(successors.iter().copied());
        }
        outcomes.push((None, otherwise));
        // An exit depends on the lines on the run whose holding changes whether it is taken.
        let last = outcomes.len() - 1;
        successors
            .iter()
            .filter(|to| outcomes.iter().any(|(_, exits)| exits.contains(to)))
            .map(|&to| {
                let when_none = outcomes[last].1.contains(&to);
                let lines = outcomes[..last].iter().filter(|(_, exits)| exits.contains(&to) != when_none).filter_map(|(text, _)| text.cloned()).collect();
                (to, lines)
            })
            .collect()
    }

    fn line_truth(&self, line: &Line, class: &str, step: Option<Option<&str>>) -> Truth {
        if line.when.is_empty() {
            return Truth::True;
        }
        line.when.iter().map(|group| group.iter().map(|cond| self.cond_truth(cond, class, step)).fold(Truth::True, Truth::and)).fold(Truth::False, Truth::or)
    }

    fn cond_truth(&self, cond: &Cond, class: &str, step: Option<Option<&str>>) -> Truth {
        let of = |holds: bool, equal: bool| if holds == equal { Truth::True } else { Truth::False };
        match cond {
            Cond::Class { names, equal } => of(names.iter().any(|name| name == class || self.is_of_class(class, name)), *equal),
            Cond::Step { names, equal } => match step {
                None => Truth::Unsure,
                Some(step) => of(step.is_some_and(|step| names.iter().any(|name| self.step_covers(name, step))), *equal),
            },
            Cond::Destination { name, equal } => match step {
                None => Truth::Unsure,
                Some(step) => of(step == Some(name.as_str()), *equal),
            },
            // How an MU lies changes along its way (ADR 0034), so the run decides.
            // An MU's values and load change along its way too, and an object's own through code.
            Cond::TimeOfDay { .. } | Cond::Compare { .. } | Cond::Orientation { .. } | Cond::Attribute { .. } | Cond::Own { .. } | Cond::Cell { .. } | Cond::Load { .. } => Truth::Run,
        }
    }
}
