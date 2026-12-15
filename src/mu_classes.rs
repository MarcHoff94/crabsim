//! Figures per MU class (ADR 0036, spec issue 235): how many MUs of a class are in the run, now,
//! on average over time and at most, and for a class of carriers the share of its MUs carrying
//! nothing, weighted by time.
//!
//! The engine knows MU kinds, not classes, so a run is given its classes as groups of kinds
//! (`SimulationRun::count_mu_classes`): a class stands for its own kinds and those of the classes
//! derived from it. Counting happens where an MU comes into the run, leaves it, or a carrier's
//! load changes, all behind the one `decides_times()` check of the boxed extras, so a run that
//! counts nothing pays nothing. Only runs that are asked to count do: one that keeps results and
//! has carriers or an expectation about an MU class.

use std::sync::Arc;

use crate::flows::MuKindId;
use crate::time::SimTime;

/// What the run counts by: each kind's groups, and which kinds carry.
#[derive(Debug, Default)]
struct Groups {
    /// By `MuKindId`: the groups the kind is in.
    of_kind: Vec<Vec<u16>>,
    /// How many groups there are.
    count: usize,
}

/// One group's counts since statistics began, the areas in MU·milliseconds.
#[derive(Debug, Clone, Copy, Default)]
struct Count {
    now: u32,
    max: u32,
    area: f64,
    /// Its MUs that can carry, and those of them carrying nothing.
    carriers: u32,
    empty: u32,
    carrier_area: f64,
    empty_area: f64,
    last: SimTime,
}

impl Count {
    fn advance(&mut self, time: SimTime) {
        let span = time.saturating_sub(self.last).as_millis() as f64;
        self.area += f64::from(self.now) * span;
        self.carrier_area += f64::from(self.carriers) * span;
        self.empty_area += f64::from(self.empty) * span;
        self.last = time;
    }
}

/// An MU class's figures since statistics began, in the order of the groups the run was given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MuClassFigures {
    /// Its MUs in the run now, carried ones included.
    pub mus: u32,
    /// How many on average over time.
    pub mean_mus: f64,
    /// The most at once.
    pub max_mus: u32,
    /// The time-weighted share of its MUs that can carry and carry nothing: `None` for a class
    /// that never had a carrier in the run.
    pub empty_share: Option<f64>,
}

/// The counts of a run, kept in its context's extras and cloned with them for a checkpoint.
#[derive(Debug, Clone)]
pub struct ClassCounts {
    groups: Arc<Groups>,
    counts: Vec<Count>,
    since: SimTime,
}

impl ClassCounts {
    /// Counting these groups of kinds, each one MU class, nothing counted yet.
    pub fn new(groups: &[Vec<MuKindId>]) -> ClassCounts {
        let mut of_kind: Vec<Vec<u16>> = Vec::new();
        for (group, kinds) in groups.iter().enumerate() {
            for &kind in kinds {
                let at = usize::from(kind);
                if of_kind.len() <= at {
                    of_kind.resize(at + 1, Vec::new());
                }
                of_kind[at].push(group as u16);
            }
        }
        let groups = Arc::new(Groups { of_kind, count: groups.len() });
        ClassCounts { counts: vec![Count::default(); groups.count], groups, since: SimTime::ZERO }
    }

    /// The same groups, nothing counted yet: what every run starts from.
    pub fn fresh(&self) -> ClassCounts {
        ClassCounts { groups: Arc::clone(&self.groups), counts: vec![Count::default(); self.groups.count], since: SimTime::ZERO }
    }

    fn each(&mut self, kind: MuKindId, time: SimTime, change: impl Fn(&mut Count)) {
        let Some(groups) = self.groups.of_kind.get(usize::from(kind)) else { return };
        for &group in groups {
            let count = &mut self.counts[usize::from(group)];
            count.advance(time);
            change(count);
            count.max = count.max.max(count.now);
        }
    }

    /// An MU of `kind` came into the run, carrying nothing; `carrier` if its kind can carry.
    pub fn made(&mut self, kind: MuKindId, carrier: bool, time: SimTime) {
        self.each(kind, time, |count| {
            count.now += 1;
            if carrier {
                count.carriers += 1;
                count.empty += 1;
            }
        });
    }

    /// An MU of `kind` left the run; `carrier` if its kind can carry, and `empty` if it carried
    /// nothing.
    pub fn gone(&mut self, kind: MuKindId, carrier: bool, empty: bool, time: SimTime) {
        self.each(kind, time, |count| {
            count.now = count.now.saturating_sub(1);
            if carrier {
                count.carriers = count.carriers.saturating_sub(1);
                if empty {
                    count.empty = count.empty.saturating_sub(1);
                }
            }
        });
    }

    /// A carrier of `kind` went from carrying nothing to carrying, or back with `empty`.
    pub fn load_changed(&mut self, kind: MuKindId, empty: bool, time: SimTime) {
        self.each(kind, time, |count| {
            if empty {
                count.empty += 1;
            } else {
                count.empty = count.empty.saturating_sub(1);
            }
        });
    }

    /// Statistics start afresh at `time`: the MUs in the run stay, the averages and maxima start
    /// from them.
    pub fn clear(&mut self, time: SimTime) {
        for count in &mut self.counts {
            *count = Count { max: count.now, last: time, ..*count };
            (count.area, count.carrier_area, count.empty_area) = (0.0, 0.0, 0.0);
        }
        self.since = time;
    }

    /// Each group's figures at `time`.
    pub fn report(&self, time: SimTime) -> Vec<MuClassFigures> {
        self.counts
            .iter()
            .map(|count| {
                let mut count = *count;
                count.advance(time);
                let span = time.saturating_sub(self.since).as_millis() as f64;
                MuClassFigures {
                    mus: count.now,
                    mean_mus: if span > 0.0 { count.area / span } else { f64::from(count.now) },
                    max_mus: count.max,
                    empty_share: if count.carrier_area > 0.0 {
                        Some(count.empty_area / count.carrier_area)
                    } else {
                        (count.carriers > 0).then(|| f64::from(count.empty) / f64::from(count.carriers))
                    },
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> SimTime {
        SimTime::from_secs(s)
    }

    #[test]
    fn a_class_counts_its_own_kinds_and_its_derived_classes() {
        // Group 0: every MU (kinds 0 and 1); group 1: the pallets (kind 1).
        let mut counts = ClassCounts::new(&[vec![0, 1], vec![1]]);
        counts.made(0, false, secs(0));
        counts.made(1, true, secs(0));
        counts.load_changed(1, false, secs(10));
        counts.gone(0, false, true, secs(20));
        let figures = counts.report(secs(40));
        assert_eq!((figures[0].mus, figures[0].max_mus), (1, 2));
        assert!((figures[0].mean_mus - 1.5).abs() < 1e-9, "{figures:?}");
        // The pallet carried nothing for 10 s of 40.
        assert_eq!(figures[1].empty_share, Some(0.25));
        assert_eq!(figures[0].empty_share, Some(0.25));
        counts.clear(secs(40));
        let figures = counts.report(secs(50));
        assert_eq!((figures[0].mus, figures[0].max_mus, figures[0].mean_mus), (1, 1, 1.0));
        assert_eq!(figures[1].empty_share, Some(0.0));
    }
}
