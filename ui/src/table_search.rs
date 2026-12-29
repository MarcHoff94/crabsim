//! Finding a text in a table or list (ADR 0047, spec issue 447, F5): every cell that shows it, the
//! model's or a run's, looked through a little in each frame, so that a long table never makes the
//! window wait. The cells in view are marked as they are drawn and need none of this, only which one
//! of how many the one selected is, and where the next is. Plain Rust with no egui types.

use crate::run_tables::Shown;
use crate::tables::{cell, Cell, Opened, Rows};
use crabsim::tables::Contents;
use crabsim_model::OwnValue;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a frame looks: a fraction of one at 60 a second.
pub const A_FRAME: Duration = Duration::from_millis(4);

/// How many cells are looked at between two looks at the clock.
const AT_ONCE: usize = 256;

/// What is looked for, in any case.
#[derive(Debug, Clone, PartialEq, Default)]
struct Needle {
    /// In small letters.
    text: String,
    ascii: bool,
}

impl Needle {
    fn new(text: &str) -> Needle {
        // Spaces alone would be in every cell of words.
        let text = if text.trim().is_empty() { String::new() } else { text.to_lowercase() };
        Needle { ascii: text.is_ascii(), text }
    }

    fn is_in(&self, words: &str) -> bool {
        let needle = self.text.as_bytes();
        if needle.is_empty() {
            return false;
        }
        if self.ascii && words.is_ascii() {
            let (first, rest) = (needle[0], &needle[1..]);
            let words = words.as_bytes();
            return (0..(words.len() + 1).saturating_sub(needle.len())).any(|at| words[at].to_ascii_lowercase() == first && words[at + 1..at + needle.len()].eq_ignore_ascii_case(rest));
        }
        words.to_lowercase().contains(&self.text)
    }
}

/// The rows looked through, held so that others can't take their place in memory unnoticed.
#[derive(Clone)]
enum Of {
    Model(Rows),
    Run(Arc<Contents>),
}

impl Of {
    fn held(shown: &Shown) -> Of {
        match shown {
            Shown::Model(rows) => Of::Model(rows.clone()),
            Shown::Run(_, contents) => Of::Run(contents.clone()),
        }
    }

    fn is(&self, shown: &Shown) -> bool {
        match (self, shown) {
            (Of::Model(rows), Shown::Model(now)) => Arc::ptr_eq(rows, now),
            (Of::Run(contents), Shown::Run(_, now)) => Arc::ptr_eq(contents, now),
            _ => false,
        }
    }
}

/// Which match the user asked for, seen from a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The first from this cell on, itself among them, as while typing.
    From(Cell),
    After(Cell),
    Before(Cell),
}

/// Looking through one state of the rows.
struct Looking {
    of: Of,
    next_row: usize,
    found: Vec<Cell>,
}

/// A search in a table: what is typed, and the cells found so far.
#[derive(Default)]
pub struct Search {
    pub text: String,
    needle: Needle,
    looking: Option<Looking>,
    /// What was looked through to the end last, and every cell found there, row by row.
    done: Option<(Of, Vec<Cell>)>,
    asked: Option<Which>,
    /// Where the search began, from which each letter typed looks anew.
    pub from: Cell,
}

impl Search {
    /// Begins at the cell selected.
    pub fn new(from: Cell) -> Search {
        Search { from, ..Search::default() }
    }

    /// Takes up what is typed by now, going to the first match from where the search began.
    pub fn typed(&mut self) {
        let needle = Needle::new(&self.text);
        if needle != self.needle {
            self.needle = needle;
            (self.looking, self.done) = (None, None);
            self.asked = (!self.needle.text.is_empty()).then_some(Which::From(self.from));
        }
    }

    /// Goes to another match, found by a later `go_on` where it isn't known yet.
    pub fn ask(&mut self, which: Which) {
        if !self.needle.text.is_empty() {
            self.asked = Some(which);
        }
    }

    /// Whether a cell that shows `words` is a match.
    pub fn marks(&self, words: &str) -> bool {
        self.needle.is_in(words)
    }

    /// Looks through the rows for as long as `time`, beginning anew where they are others than last
    /// time: a run's that change faster than they are looked through are looked through to the end
    /// first, so that there is a count at all. Gives the match asked for once it is known.
    pub fn go_on(&mut self, table: &Opened, shown: &Shown, time: Duration) -> Option<Cell> {
        if self.needle.text.is_empty() {
            return None;
        }
        let begun = Instant::now();
        if self.looking.is_none() && !self.done.as_ref().is_some_and(|(of, _)| of.is(shown)) {
            self.looking = Some(Looking { of: Of::held(shown), next_row: 0, found: Vec::new() });
        }
        if let Some(looking) = &mut self.looking {
            // The same table with the rows as they were when this look began.
            let its = match (&looking.of, shown) {
                (Of::Model(rows), Shown::Model(_)) => Shown::Model(rows.clone()),
                (Of::Run(contents), Shown::Run(run, _)) => Shown::Run(*run, contents.clone()),
                // A run began or ended.
                (_, shown) => {
                    *looking = Looking { of: Of::held(shown), next_row: 0, found: Vec::new() };
                    shown.clone()
                }
            };
            let (rows, columns) = (its.count(), table.columns.columns.len());
            let step = (AT_ONCE / columns.max(1)).max(1);
            while looking.next_row < rows {
                let until = (looking.next_row + step).min(rows);
                for row in looking.next_row..until {
                    let cells = (0..columns).map(|column| Cell { row, column });
                    looking.found.extend(cells.filter(|&at| self.needle.is_in_cell(table, &its, at)));
                }
                looking.next_row = until;
                if begun.elapsed() >= time {
                    break;
                }
            }
            if looking.next_row >= rows {
                self.done = self.looking.take().map(|looking| (looking.of, looking.found));
            }
        }
        let went = self.asked.and_then(|which| self.find(which))?;
        self.asked = None;
        went
    }

    /// The match asked for: none within for none at all, and none while it isn't known.
    fn find(&self, which: Which) -> Option<Option<Cell>> {
        let known = |found: &[Cell]| match which {
            Which::From(cell) => found.get(found.partition_point(|at| *at < cell)).copied(),
            Which::After(cell) => found.get(found.partition_point(|at| *at <= cell)).copied(),
            Which::Before(cell) => found.partition_point(|at| *at < cell).checked_sub(1).map(|at| found[at]),
        };
        if let Some((_, found)) = &self.done {
            // Past the last it goes on at the first, and before the first at the last.
            let round = if matches!(which, Which::Before(_)) { found.last() } else { found.first() };
            return Some(known(found).or(round.copied()));
        }
        // What was found so far has every match up to where it looked.
        let looking = self.looking.as_ref()?;
        (!matches!(which, Which::Before(_))).then(|| known(&looking.found).map(Some)).flatten()
    }

    /// Whether there is more to look through, so that another frame has to come.
    pub fn is_looking(&self) -> bool {
        self.looking.is_some()
    }

    /// Which match the cell selected is, of how many: empty until something is typed.
    pub fn words(&self, selected: Option<Cell>) -> String {
        match &self.done {
            _ if self.needle.text.is_empty() => String::new(),
            None => "Looking\u{2026}".to_string(),
            Some((_, found)) if found.is_empty() => "Not found".to_string(),
            Some((_, found)) => match selected.and_then(|cell| found.binary_search(&cell).ok()) {
                Some(place) => format!("{} of {}", place + 1, found.len()),
                None => format!("{} found", found.len()),
            },
        }
    }

    /// Whether what was typed is in no cell.
    pub fn found_nothing(&self) -> bool {
        self.done.as_ref().is_some_and(|(_, found)| found.is_empty())
    }
}

impl Needle {
    fn is_in_cell(&self, table: &Opened, rows: &Shown, at: Cell) -> bool {
        // A text of the model's is looked at where it is.
        if let Shown::Model(rows) = rows
            && let Some(OwnValue::Text(text)) = cell(rows, table.is_list(), at)
        {
            return self.is_in(text);
        }
        self.is_in(&rows.text(table, at))
    }
}
