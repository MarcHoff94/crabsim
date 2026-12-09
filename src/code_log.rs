//! User code's log lines as a log window shows them (ADR 0029, spec issue 156, PR 4): fed every
//! output of a live session, in order, as a `Picture` is. Lines arrive as they are computed, so
//! some lie after shown time, which a view greys. A full state drops the lines after its time,
//! as going back throws that future away, and a run not initialised, after Reset, drops them all.
//! It keeps at most `capacity` lines, dropping the oldest and counting them.

use std::collections::VecDeque;

use crate::hooks::LoggedLine;
use crate::live_session::SessionOutput;
use crate::time::SimTime;

/// The lines a log window keeps by default.
pub const LOG_KEPT: usize = 10_000;

#[derive(Debug, Clone)]
pub struct CodeLog {
    lines: VecDeque<LoggedLine>,
    capacity: usize,
    dropped: u64,
    shown: SimTime,
}

impl Default for CodeLog {
    fn default() -> Self {
        CodeLog::new(LOG_KEPT)
    }
}

impl CodeLog {
    pub fn new(capacity: usize) -> CodeLog {
        CodeLog { lines: VecDeque::new(), capacity: capacity.max(1), dropped: 0, shown: SimTime::ZERO }
    }

    /// Takes in one output of a live session.
    pub fn observe(&mut self, output: &SessionOutput) {
        match output {
            SessionOutput::LogLines(lines) => {
                for line in lines {
                    if self.lines.len() == self.capacity {
                        self.lines.pop_front();
                        self.dropped += 1;
                    }
                    self.lines.push_back(line.clone());
                }
            }
            SessionOutput::State(state) if !state.initialised => self.clear(),
            SessionOutput::State(state) => {
                while self.lines.back().is_some_and(|line| line.time > state.time) {
                    self.lines.pop_back();
                }
                self.shown = state.time;
            }
            SessionOutput::ShownTime(time) => self.shown = *time,
            SessionOutput::Occurrences(occurrences) => {
                if let Some(last) = occurrences.last() {
                    self.shown = self.shown.max(last.time);
                }
            }
            _ => {}
        }
    }

    /// Forgets every line, as when another model opens.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.dropped = 0;
        self.shown = SimTime::ZERO;
    }

    /// The lines kept, oldest first.
    pub fn lines(&self) -> impl ExactSizeIterator<Item = &LoggedLine> + DoubleEndedIterator {
        self.lines.iter()
    }

    /// How many lines are up to shown time: the rest were computed ahead of it.
    pub fn shown_count(&self) -> usize {
        self.lines.partition_point(|line| line.time <= self.shown)
    }

    /// The oldest lines dropped to keep within the capacity.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn shown(&self) -> SimTime {
        self.shown
    }
}
