//! When/then lines as rows (ADR 0030, ADR 0044): a line that sends an MU class to an object, or
//! gives it a time, is an MU class and an object picked from lists, or a time typed. Every other
//! line is a row of text, and the whole can be edited as text. Plain Rust with no egui types, so
//! it is tested without a window.

use crabsim::time::parse_time;
use crabsim_model::rules::{Act, Cond, Line, LineTime, TimeLine};

/// What a line gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// The object an MU goes to: a distribution's lines.
    Object,
    /// How long an MU is worked on: a process time's lines.
    Time,
}

impl Gives {
    /// A line to start from when writing one as text.
    fn example(self) -> &'static str {
        match self {
            Gives::Object => "when class = Frame then smallest working_share",
            Gives::Time => "when step = Deburr then 1:20",
        }
    }
}

/// What a line gives where the object's or Station's own strategy or time decides, as it says it.
pub const DEFAULT: &str = "default";

/// One line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleRow {
    /// `when class = <class> then to <object>`, or `then <time>`, or for either
    /// `then default`. Either is empty until it is picked.
    Class { class: String, then: String },
    /// Any other line, as text.
    Text(String),
}

/// An attribute's when/then lines, in the order they are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRows {
    pub gives: Gives,
    pub rows: Vec<RuleRow>,
    /// The whole as text, one line a line, while it is edited so.
    pub text: Option<String>,
}

impl RuleRows {
    /// The rows of lines as a model file writes them.
    pub fn from_lines<'a>(gives: Gives, lines: impl IntoIterator<Item = &'a str>) -> RuleRows {
        RuleRows { gives, rows: lines.into_iter().map(str::trim).filter(|line| !line.is_empty()).map(|line| read_row(gives, line)).collect(), text: None }
    }

    /// The lines as a model file writes them, or what is wrong with the first row that isn't
    /// whole. What a line of text says is the model file's check.
    pub fn lines(&self) -> Result<Vec<String>, String> {
        if let Some(text) = &self.text {
            return Ok(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect());
        }
        let mut lines = Vec::new();
        for (place, row) in self.rows.iter().enumerate() {
            lines.push(match row {
                RuleRow::Class { class, .. } if class.trim().is_empty() => return Err(format!("rule {} needs an MU class: pick one", place + 1)),
                RuleRow::Class { then, .. } if then.trim().is_empty() => {
                    return Err(match self.gives {
                        Gives::Object => format!("rule {} needs an object: pick one", place + 1),
                        Gives::Time => format!("rule {} needs a time, or `{DEFAULT}` for the Station's own", place + 1),
                    });
                }
                RuleRow::Class { then, .. } if self.gives == Gives::Time && then.trim() != DEFAULT && parse_time(then.trim()).is_none() => {
                    return Err(format!("rule {}: `{}` isn't a time: type one such as 45s, 2min or 1:30", place + 1, then.trim()));
                }
                RuleRow::Class { class, then } => self.written(class, then),
                RuleRow::Text(line) if line.trim().is_empty() => return Err(format!("rule {} is empty: write it, or remove it", place + 1)),
                RuleRow::Text(line) => line.trim().to_string(),
            });
        }
        Ok(lines)
    }

    fn written(&self, class: &str, then: &str) -> String {
        let to = if self.gives == Gives::Object && then.trim() != DEFAULT { "to " } else { "" };
        format!("when class = {} then {to}{}", class.trim(), then.trim())
    }

    /// Adds a row for an MU class.
    pub fn add_class(&mut self) {
        self.rows.push(RuleRow::Class { class: String::new(), then: String::new() });
    }

    /// Adds a row of text, a line of another kind to start from.
    pub fn add_text(&mut self) {
        self.rows.push(RuleRow::Text(self.gives.example().to_string()));
    }

    pub fn remove(&mut self, place: usize) {
        if place < self.rows.len() {
            self.rows.remove(place);
        }
    }

    /// Swaps the row at `place` with the one after it.
    pub fn swap_with_next(&mut self, place: usize) {
        if place + 1 < self.rows.len() {
            self.rows.swap(place, place + 1);
        }
    }

    /// Whether a row was added and isn't whole yet, so nothing is wrong, only unfinished.
    pub fn unfinished(&self) -> bool {
        self.text.is_none() && self.rows.iter().any(|row| matches!(row, RuleRow::Class { class, then } if class.trim().is_empty() || then.trim().is_empty()))
    }

    /// Edits the whole as text, as far as the rows can be written.
    pub fn as_text(&mut self) {
        let line = |row: &RuleRow| match row {
            RuleRow::Text(line) => line.trim().to_string(),
            RuleRow::Class { class, then } => self.written(class, if then.trim().is_empty() { DEFAULT } else { then }),
        };
        self.text = Some(self.rows.iter().map(line).collect::<Vec<_>>().join("\n"));
    }

    /// Back from text to rows.
    pub fn as_rows(&mut self) {
        if let Some(text) = self.text.take() {
            self.rows = RuleRows::from_lines(self.gives, text.lines()).rows;
        }
    }
}

/// The row a line is: one of an MU class only where the row writes it back letter for letter.
fn read_row(gives: Gives, line: &str) -> RuleRow {
    let one_class = |when: &[Vec<Cond>]| match when {
        [conditions] => match conditions.as_slice() {
            [Cond::Class { names, equal: true }] => match names.as_slice() {
                [class] => Some(class.clone()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    let row = match gives {
        Gives::Object => Line::parse(line).ok().and_then(|line| {
            let then = match line.then {
                Act::To(object) => object,
                Act::Default => DEFAULT.to_string(),
                _ => return None,
            };
            Some(RuleRow::Class { class: one_class(&line.when)?, then })
        }),
        Gives::Time => TimeLine::parse(line).ok().and_then(|line| {
            let then = match line.then {
                LineTime::Own => DEFAULT.to_string(),
                LineTime::Fixed(_, written) => written,
                // A table's cell (ADR 0044) stays the line it is.
                LineTime::Cell(_) => return None,
            };
            Some(RuleRow::Class { class: one_class(&line.when)?, then })
        }),
    };
    row.filter(|row| RuleRows { gives, rows: vec![row.clone()], text: None }.lines().is_ok_and(|lines| lines == [line])).unwrap_or_else(|| RuleRow::Text(line.to_string()))
}
