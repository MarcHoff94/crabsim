//! What code asks of a table's rows, as the interface passes it (addition 5, ADR 0047): a list of
//! terms, each a condition's comparison, a join of the two before it, or a column to sort by. In a
//! module's memory a term takes 32 bytes: six `i32`s, the op, the kind of its value, the column's
//! place or the address of its name, the name's length or -1 for a place, the address of a text and
//! its length, and the value as an `f64`.

pub use crabsim::search::ColumnBy;
use crabsim::search::{Against, Comparison, SortBy, Term, ValueKind};

/// The bytes a term takes in a module's memory.
pub const TERM_SIZE: usize = 32;

/// What a term is, by number. The comparisons are a condition's, `ASCENDING` and `DESCENDING` a
/// sort's.
pub mod op {
    pub const IS: i32 = 0;
    pub const IS_NOT: i32 = 1;
    pub const BELOW: i32 = 2;
    pub const AT_MOST: i32 = 3;
    pub const ABOVE: i32 = 4;
    pub const AT_LEAST: i32 = 5;
    pub const CONTAINS: i32 = 6;
    pub const IS_EMPTY: i32 = 7;
    pub const AND: i32 = 8;
    pub const OR: i32 = 9;
    pub const ASCENDING: i32 = 10;
    pub const DESCENDING: i32 = 11;
}

/// What a value is, by number.
pub mod kind {
    pub const NOTHING: i32 = 0;
    pub const INT: i32 = 1;
    pub const FLOAT: i32 = 2;
    pub const BOOL: i32 = 3;
    pub const TIME: i32 = 4;
    pub const LENGTH: i32 = 5;
    pub const SPEED: i32 = 6;
    pub const SHARE: i32 = 7;
    pub const ANGLE: i32 = 8;
    pub const OBJECT: i32 = 9;
    pub const CLASS: i32 = 10;
    pub const TEXT: i32 = 11;
}

/// A term with its texts at hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CodeTerm<'a> {
    pub op: i32,
    pub kind: i32,
    pub column: ColumnBy<'a>,
    pub text: &'a str,
    pub value: f64,
}

impl<'a> CodeTerm<'a> {
    /// The term of a condition it is, or `None` where its numbers name none.
    pub fn condition(self) -> Option<Term<'a>> {
        let comparison = match self.op {
            op::IS => Comparison::Is,
            op::IS_NOT => Comparison::IsNot,
            op::BELOW => Comparison::Below,
            op::AT_MOST => Comparison::AtMost,
            op::ABOVE => Comparison::Above,
            op::AT_LEAST => Comparison::AtLeast,
            op::CONTAINS => Comparison::Contains,
            op::IS_EMPTY => Comparison::IsEmpty,
            op::AND => return Some(Term::And),
            op::OR => return Some(Term::Or),
            _ => return None,
        };
        let number = |kind| Against::Number(kind, self.value);
        let against = match self.kind {
            kind::NOTHING => Against::Nothing,
            kind::INT => number(ValueKind::Int),
            kind::FLOAT => number(ValueKind::Float),
            kind::BOOL => number(ValueKind::Bool),
            kind::TIME => number(ValueKind::Time),
            kind::LENGTH => number(ValueKind::Length),
            kind::SPEED => number(ValueKind::Speed),
            kind::SHARE => number(ValueKind::Share),
            kind::ANGLE => number(ValueKind::Angle),
            kind::OBJECT => number(ValueKind::Object),
            kind::CLASS => number(ValueKind::Class),
            kind::TEXT => Against::Text(self.text),
            _ => return None,
        };
        Some(Term::Test { column: self.column, comparison, against })
    }

    /// The column to sort by it is, or `None`.
    pub fn sort(self) -> Option<SortBy<'a>> {
        match self.op {
            op::ASCENDING => Some(SortBy { column: self.column, descending: false }),
            op::DESCENDING => Some(SortBy { column: self.column, descending: true }),
            _ => None,
        }
    }

    /// The term these bytes of a module's memory are, `text` giving the text at an address, of a
    /// length.
    pub(crate) fn read<E>(bytes: &[u8; TERM_SIZE], text: impl Fn(i32, i32) -> Result<&'a str, E>) -> Result<CodeTerm<'a>, E> {
        let int = |at: usize| i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let (column, name) = (int(8), int(12));
        Ok(CodeTerm {
            op: int(0),
            kind: int(4),
            column: if name < 0 { ColumnBy::Place(column as u32) } else { ColumnBy::Name(text(column, name)?) },
            text: if int(4) == kind::TEXT { text(int(16), int(20))? } else { "" },
            value: f64::from_le_bytes(std::array::from_fn(|at| bytes[24 + at])),
        })
    }
}
