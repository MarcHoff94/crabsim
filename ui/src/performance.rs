//! The Performance window's figures (spec issue 156, PR 4), with no egui types: from the live
//! session's `SessionPerformance` reports, how fast the run computes over the latest stretch,
//! how far it has computed ahead of shown time, and how much of the wall time is the model's
//! code, apart from crabsim's own.

use std::collections::VecDeque;
use std::time::Duration;

use crabsim::{HookFigures, SessionPerformance, SimTime};

/// The stretch of wall time rates are worked out over.
pub const STRETCH: Duration = Duration::from_secs(2);

/// One report, with the window's wall time when it came.
#[derive(Debug, Clone)]
struct Sample {
    wall: Duration,
    events: u64,
    computed_to: SimTime,
    computing: Duration,
    code_wall: Duration,
}

/// The rates over the latest stretch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub events_per_second: f64,
    /// Simulated seconds per wall second.
    pub speed: f64,
    /// The share of the computing time that was spent at the window's own pace, working rather
    /// than waiting: computing time over wall time.
    pub busy_share: f64,
    /// The share of the computing time that the code's calls took.
    pub code_share: f64,
}

#[derive(Debug, Clone, Default)]
pub struct PerformanceView {
    samples: VecDeque<Sample>,
    latest: Option<SessionPerformance>,
}

impl PerformanceView {
    /// Takes in a report read at the window's wall time `wall`. A report going backwards, as
    /// after going back or Reset, starts the stretch afresh.
    pub fn observe(&mut self, report: &SessionPerformance, wall: Duration) {
        let code_wall = report.code.iter().map(|figures| figures.wall).sum();
        let sample = Sample { wall, events: report.events, computed_to: report.computed_to, computing: report.computing, code_wall };
        if self.samples.back().is_some_and(|last| sample.events < last.events || sample.code_wall < last.code_wall) {
            self.samples.clear();
        }
        self.samples.push_back(sample);
        while self.samples.len() > 2 && self.samples.get(1).is_some_and(|second| wall.saturating_sub(second.wall) >= STRETCH) {
            self.samples.pop_front();
        }
        self.latest = Some(report.clone());
    }

    /// The latest report, if any came.
    pub fn latest(&self) -> Option<&SessionPerformance> {
        self.latest.as_ref()
    }

    /// The rates since the oldest report in the stretch, once two came at different times.
    pub fn rates(&self) -> Option<Rates> {
        let (first, last) = (self.samples.front()?, self.samples.back()?);
        let wall = last.wall.checked_sub(first.wall).filter(|wall| !wall.is_zero())?.as_secs_f64();
        let computing = last.computing.saturating_sub(first.computing).as_secs_f64();
        let code = last.code_wall.saturating_sub(first.code_wall).as_secs_f64();
        Some(Rates {
            events_per_second: (last.events - first.events) as f64 / wall,
            speed: last.computed_to.saturating_sub(first.computed_to).as_secs_f64() / wall,
            busy_share: (computing / wall).min(1.0),
            code_share: if computing > 0.0 { (code / computing).min(1.0) } else { 0.0 },
        })
    }

    /// How far the run has computed ahead of shown time.
    pub fn ahead(&self) -> Option<SimTime> {
        self.latest.as_ref().map(|latest| latest.computed_to.saturating_sub(latest.shown))
    }

    /// Each hook function's figures at each object so far, the most wall time first.
    pub fn functions(&self) -> Vec<&HookFigures> {
        let mut functions: Vec<&HookFigures> = self.latest.iter().flat_map(|latest| &latest.code).collect();
        functions.sort_by(|a, b| b.wall.cmp(&a.wall).then(a.function.cmp(&b.function)).then(a.object.cmp(&b.object)));
        functions
    }
}
