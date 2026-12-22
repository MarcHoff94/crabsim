//! User code's log lines as a log window shows them (ADR 0029, spec issue 156, PR 4): fed every
//! output of a live session, in order, as a `Picture` is. Lines arrive as they are computed, so
//! some lie after shown time, which a view greys. `FutureDropped` drops the lines after its time,
//! and a run not initialised, after Reset, drops them all. It keeps at most `capacity` lines up to
//! shown time, dropping the oldest and counting them. Those computed ahead come on top, since
//! dropping any would leave a hole at shown time later: as many as a session computes ahead while
//! animated, and in a race those logged until it next reports shown time.

use std::collections::VecDeque;

use crate::hooks::LoggedLine;
use crate::live_session::SessionOutput;
use crate::time::SimTime;

/// The lines up to shown time a log window keeps by default.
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
                self.lines.extend(lines.iter().cloned());
                self.trim();
            }
            SessionOutput::FutureDropped(after) => {
                while self.lines.back().is_some_and(|line| line.time > *after) {
                    self.lines.pop_back();
                }
            }
            SessionOutput::State(state) if !state.initialised => self.clear(),
            SessionOutput::State(state) => self.show(state.time),
            SessionOutput::ShownTime(time) => self.show(*time),
            SessionOutput::Occurrences(occurrences) => {
                if let Some(last) = occurrences.last() {
                    self.show(self.shown.max(last.time));
                }
            }
            _ => {}
        }
    }

    fn show(&mut self, time: SimTime) {
        self.shown = time;
        self.trim();
    }

    /// Drops the oldest lines up to shown time past the capacity.
    fn trim(&mut self) {
        if self.lines.len() > self.capacity {
            let over = self.shown_count().saturating_sub(self.capacity);
            self.lines.drain(..over);
            self.dropped += over as u64;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(seconds: std::ops::Range<u64>) -> SessionOutput {
        SessionOutput::LogLines(seconds.map(|s| LoggedLine { time: SimTime::from_secs(s), object: None, function: "f".into(), message: s.to_string() }).collect())
    }

    fn kept(log: &CodeLog) -> Vec<u64> {
        log.lines().map(|line| line.time.as_secs()).collect()
    }

    #[test]
    fn lines_computed_ahead_never_push_out_those_at_shown_time() {
        let mut log = CodeLog::new(3);
        log.observe(&lines(0..10));
        assert_eq!((kept(&log).len(), log.dropped()), (10, 0), "only the line at 0 is shown");

        log.observe(&SessionOutput::ShownTime(SimTime::from_secs(5)));
        assert_eq!(kept(&log), [3, 4, 5, 6, 7, 8, 9], "the latest 3 up to shown time, and those ahead");
        assert_eq!((log.shown_count(), log.dropped()), (3, 3));

        log.observe(&lines(10..12));
        assert_eq!((log.shown_count(), log.dropped()), (3, 3));
    }

    #[test]
    fn only_a_future_dropped_takes_the_lines_after_it() {
        let mut log = CodeLog::new(100);
        log.observe(&lines(0..10));
        log.observe(&SessionOutput::ShownTime(SimTime::from_secs(5)));
        log.observe(&SessionOutput::FutureDropped(SimTime::from_secs(5)));
        assert_eq!(kept(&log), [0, 1, 2, 3, 4, 5]);
        log.observe(&lines(7..9));
        assert_eq!(kept(&log), [0, 1, 2, 3, 4, 5, 7, 8], "computed anew");
    }
}
