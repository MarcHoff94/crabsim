//! Finding, counting, ordering and adding up a table's rows (ADR 0047, spec issue 447 F1).
//!
//! A condition is worked out for its table once, into what each comparison means for the numbers a
//! column's cells are, and then held against the rows:
//!
//! - **64 rows at a time, without a branch among them,** so the compiler compares several at once.
//!   Whether any row of a block matches is known before the place in it is looked for, which is
//!   about four times as fast as a plain loop.
//! - **Two columns are compared in one pass** where all that is asked is whether a block has a match
//!   (`Screen`). Which of its rows match, kept in a mask for conditions of any shape, costs over
//!   twice as much and is left for the blocks that have one.
//! - **A comparison is skipped where it can't matter:** the second of two joined by `and` in a block
//!   where the first holds for no row, of two joined by `or` where it holds for all. One for
//!   equality goes first, since it leaves out most.
//! - **What the row index finds isn't searched for:** a condition that an entry of the row index is
//!   some value can hold for one row only, which is read like any lookup, whatever the length.
//!
//! It knows only `Contents`, so the rows of a run and those of a model are searched alike.

use crate::attributes::Texts;
use crate::tables::{Column, Contents, TableError, TableErrorKind};
use crate::types::Type;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

/// How a cell is compared. An empty cell matches `IsEmpty` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Is,
    IsNot,
    Below,
    AtMost,
    Above,
    AtLeast,
    /// A text holds the other somewhere, in the same case.
    Contains,
    IsEmpty,
}

/// What a value that a cell is compared with is, which has to fit the column's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Int,
    Float,
    Bool,
    Time,
    Length,
    Speed,
    Share,
    Angle,
    Object,
    Class,
}

/// What a cell is compared with: a number as the run holds it, or a text, a word of an enum too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Against<'a> {
    /// For `IsEmpty`.
    Nothing,
    Number(ValueKind, f64),
    Text(&'a str),
}

/// A column by its place, from 0, or by its heading as it is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnBy<'a> {
    Place(u32),
    Name(&'a str),
}

/// A part of a condition. A condition is a list of them in which `And` and `Or` join the two
/// before them: `Status is open, Due below 8:00, And`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Term<'a> {
    Test { column: ColumnBy<'a>, comparison: Comparison, against: Against<'a> },
    And,
    Or,
}

/// How many terms a condition may have.
pub const TERMS_LIMIT: usize = 1_000;

/// A column to sort by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SortBy<'a> {
    pub column: ColumnBy<'a>,
    pub descending: bool,
}

/// A figure of a column's cells, empty ones left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnFigure {
    Sum,
    Min,
    Max,
    Mean,
}

fn refused(kind: TableErrorKind, reason: impl Into<String>) -> TableError {
    TableError { kind, reason: reason.into() }
}

/// The order of the alphabet, `apple` before `Bolt`: whatever the case first, then by it.
pub fn alphabetical(a: &str, b: &str) -> Ordering {
    let folded = |text: &'_ str| text.chars().flat_map(char::to_lowercase).collect::<Vec<char>>();
    if a.is_ascii() && b.is_ascii() {
        let folded = |text: &str| text.bytes().map(|byte| byte.to_ascii_lowercase()).collect::<Vec<u8>>();
        return folded(a).cmp(&folded(b)).then_with(|| a.cmp(b));
    }
    folded(a).cmp(&folded(b)).then_with(|| a.cmp(b))
}

impl ColumnBy<'_> {
    fn find(self, contents: &Contents) -> Result<u32, TableError> {
        match self {
            ColumnBy::Place(place) if place < contents.columns() => Ok(place),
            ColumnBy::Place(place) => Err(refused(TableErrorKind::NoColumn, format!("there is no column #{}, only {}", u64::from(place) + 1, contents.columns()))),
            ColumnBy::Name(name) => contents.shape().column_named(name).ok_or_else(|| refused(TableErrorKind::NoColumn, format!("there is no column \"{name}\""))),
        }
    }
}

// ---------- Blocks of rows ----------

const BLOCK: usize = 64;
/// How many cells of several columns are compared side by side: written so, the compiler makes them
/// instructions on several at once, and one row at a time otherwise, four times as slow.
const LANES: usize = 4;

/// For each row of a block all bits, where it matches, or none.
type Mask = [u64; BLOCK];

#[inline(always)]
fn all_bits(holds: bool) -> u64 {
    if holds { !0 } else { 0 }
}

/// Whether any of these cells matches, looking at all of them.
#[inline(always)]
fn any<const N: usize>(cells: &[f64; N], holds: impl Fn(f64) -> bool) -> bool {
    cells.iter().fold(0, |any, &cell| any | all_bits(holds(cell))) != 0
}

#[inline(always)]
fn first_where(cells: &[f64], holds: impl Fn(f64) -> bool + Copy) -> Option<usize> {
    let place = |cells: &[f64]| cells.iter().position(|&cell| holds(cell));
    let (blocks, rest) = cells.as_chunks::<BLOCK>();
    if let Some(at) = blocks.iter().position(|block| any(block, holds)) {
        return place(&blocks[at]).map(|place| at * BLOCK + place);
    }
    let (eights, last) = rest.as_chunks::<8>();
    let from = cells.len() - rest.len();
    if let Some(at) = eights.iter().position(|eight| any(eight, holds)) {
        return place(&eights[at]).map(|place| from + at * 8 + place);
    }
    place(last).map(|place| cells.len() - last.len() + place)
}

#[inline(always)]
fn all_where(cells: &[f64], holds: impl Fn(f64) -> bool + Copy, found: &mut Vec<u32>) {
    for (block, from) in cells.chunks(BLOCK).zip((0u32..).step_by(BLOCK)) {
        if block.first_chunk::<BLOCK>().is_none_or(|block| any(block, holds)) {
            found.extend(block.iter().zip(from..).filter(|(&cell, _)| holds(cell)).map(|(_, row)| row));
        }
    }
}

#[inline(always)]
fn count_where(cells: &[f64], holds: impl Fn(f64) -> bool) -> u32 {
    cells.iter().fold(0u64, |count, &cell| count + u64::from(holds(cell))) as u32
}

// ---------- Conditions ----------

/// A comparison as it is made on a column's numbers. An empty cell is no number, and fails each but
/// the one for it.
#[derive(Debug, Clone)]
enum Check<'a> {
    Is(f64),
    IsNot(f64),
    Below(f64),
    AtMost(f64),
    Above(f64),
    AtLeast(f64),
    Empty,
    Filled,
    Never,
    Text(Box<TextCheck<'a>>),
}

/// A comparison of texts beyond being the same, whose cells are only the texts' places: each text is
/// compared once, however many cells hold it.
#[derive(Debug, Clone)]
struct TextCheck<'a> {
    comparison: Comparison,
    with: &'a str,
    texts: &'a Texts,
    /// By a text's place, 1 where it matches and 2 where it doesn't. Empty for a table so short that
    /// comparing each cell costs less.
    known: Vec<u8>,
}

impl TextCheck<'_> {
    fn compare(&self, cell: f64) -> bool {
        let Some(text) = self.texts.text(cell) else { return false };
        let order = || alphabetical(text, self.with);
        match self.comparison {
            Comparison::Contains => text.contains(self.with),
            Comparison::Below => order().is_lt(),
            Comparison::AtMost => order().is_le(),
            Comparison::Above => order().is_gt(),
            Comparison::AtLeast => order().is_ge(),
            Comparison::Is | Comparison::IsNot | Comparison::IsEmpty => unreachable!("compared as numbers"),
        }
    }

    fn holds(&mut self, cell: f64) -> bool {
        if cell.is_nan() {
            return false;
        }
        match self.known.get(cell as usize) {
            Some(1) => true,
            Some(2) => false,
            _ => {
                let holds = self.compare(cell);
                if let Some(known) = self.known.get_mut(cell as usize) {
                    *known = if holds { 1 } else { 2 };
                }
                holds
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Test<'a> {
    cells: &'a [f64],
    check: Check<'a>,
}

/// Runs `$body` with `$holds` the check on numbers, compiled for each on its own, or `$otherwise`
/// with the check on texts.
macro_rules! by_check {
    ($check:expr, |$holds:ident| $body:expr, |$text:ident| $otherwise:expr) => {
        match $check {
            Check::Is(with) => { let with = *with; let $holds = move |cell: f64| cell == with; $body }
            // Of a cell without a value both are false.
            Check::IsNot(with) => { let with = *with; let $holds = move |cell: f64| (cell < with) | (cell > with); $body }
            Check::Below(with) => { let with = *with; let $holds = move |cell: f64| cell < with; $body }
            Check::AtMost(with) => { let with = *with; let $holds = move |cell: f64| cell <= with; $body }
            Check::Above(with) => { let with = *with; let $holds = move |cell: f64| cell > with; $body }
            Check::AtLeast(with) => { let with = *with; let $holds = move |cell: f64| cell >= with; $body }
            Check::Empty => { let $holds = |cell: f64| cell.is_nan(); $body }
            Check::Filled => { let $holds = |cell: f64| !cell.is_nan(); $body }
            Check::Never => { let $holds = |_: f64| false; $body }
            Check::Text($text) => $otherwise,
        }
    };
}

/// How a comparison goes together with what is on top of the pile.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Join {
    /// It doesn't: it is a new one on the pile.
    New,
    And,
    Or,
}

/// Puts what each of a block's cells gives into the mask, and says whether any row matches.
#[inline(always)]
fn fill(mask: &mut Mask, cells: &[f64], join: Join, holds: impl Fn(f64) -> bool) -> bool {
    #[inline(always)]
    fn pass(mask: &mut Mask, cells: &[f64], row: impl Fn(u64, f64) -> u64) -> bool {
        let mut any = [0; LANES];
        let (fours, last) = cells.as_chunks::<LANES>();
        let (mask, others) = mask.split_at_mut(fours.len() * LANES);
        for (rows, cells) in mask.as_chunks_mut::<LANES>().0.iter_mut().zip(fours) {
            for lane in 0..LANES {
                rows[lane] = row(rows[lane], cells[lane]);
                any[lane] |= rows[lane];
            }
        }
        for (was, &cell) in others.iter_mut().zip(last) {
            *was = row(*was, cell);
            any[0] |= *was;
        }
        any.into_iter().fold(0, |any, lane| any | lane) != 0
    }
    match join {
        Join::New => pass(mask, cells, |_, cell| all_bits(holds(cell))),
        Join::And => pass(mask, cells, |was, cell| was & all_bits(holds(cell))),
        Join::Or => pass(mask, cells, |was, cell| was | all_bits(holds(cell))),
    }
}

impl Test<'_> {
    /// Whether few rows match, as a guess.
    fn rare(&self) -> bool {
        matches!(self.check, Check::Is(_) | Check::Never)
    }

    /// Joins which of these rows match with the mask, and says whether any does then.
    fn fill(&mut self, rows: Range<usize>, mask: &mut Mask, join: Join) -> bool {
        let cells = &self.cells[rows];
        by_check!(&mut self.check, |holds| fill(mask, cells, join, holds), |text| {
            for (row, &cell) in mask.iter_mut().zip(cells) {
                match join {
                    Join::New => *row = all_bits(text.holds(cell)),
                    Join::And => *row &= all_bits(*row != 0 && text.holds(cell)),
                    Join::Or => *row |= all_bits(*row != 0 || text.holds(cell)),
                }
            }
            mask.iter().any(|&row| row != 0)
        })
    }

    fn first(&mut self, from: usize) -> Option<u32> {
        let cells = &self.cells[from..];
        by_check!(&mut self.check, |holds| first_where(cells, holds), |text| cells.iter().position(|&cell| text.holds(cell))).map(|at| (from + at) as u32)
    }

    fn all(&mut self) -> Vec<u32> {
        let (cells, mut found) = (self.cells, Vec::new());
        by_check!(&mut self.check, |holds| all_where(cells, holds, &mut found), |text| found.extend((0u32..).zip(cells).filter(|(_, &cell)| text.holds(cell)).map(|(row, _)| row)));
        found
    }

    fn count(&mut self) -> u32 {
        let cells = self.cells;
        by_check!(&mut self.check, |holds| count_where(cells, holds), |text| cells.iter().filter(|&&cell| text.holds(cell)).count() as u32)
    }
}

/// A step in working out a condition of several comparisons for a block. What parts of it find lies
/// on a pile, and each comparison is joined with the one on top, or a new one there.
#[derive(Debug, Clone)]
enum Step<'a> {
    Test(Test<'a>, Join),
    /// Goes on this many steps later if no row on top of the pile matches, as an `And` can't change.
    SkipIfNone(usize),
    /// The same if all match, for an `Or`.
    SkipIfAll(usize),
    /// Joins the two on top of the pile.
    And,
    Or,
}

/// A comparison with a number that is made fastest: what is below 5 is at most the number before it.
#[derive(Debug, Clone, Copy)]
enum Bound {
    Is(f64),
    AtMost(f64),
    AtLeast(f64),
}

#[derive(Debug, Clone, Copy)]
struct Quick<'a> {
    cells: &'a [f64],
    bound: Bound,
}

impl<'a> Quick<'a> {
    fn of(test: &Test<'a>) -> Option<Quick<'a>> {
        let bound = match test.check {
            Check::Is(with) => Bound::Is(with),
            Check::Below(with) => Bound::AtMost(with.next_down()),
            Check::AtMost(with) => Bound::AtMost(with),
            Check::Above(with) => Bound::AtLeast(with.next_up()),
            Check::AtLeast(with) => Bound::AtLeast(with),
            Check::IsNot(_) | Check::Empty | Check::Filled | Check::Never | Check::Text(_) => return None,
        };
        Some(Quick { cells: test.cells, bound })
    }
}

/// What a block needs for any of its rows to match. Two columns compared in one pass, with nothing
/// kept, take less than half of what the steps do, which are left for the blocks that have it.
#[derive(Debug, Clone, Copy)]
enum Screen<'a> {
    /// Nothing that is quick to find.
    None,
    One(Quick<'a>),
    Both(Quick<'a>, Quick<'a>),
    Either(Quick<'a>, Quick<'a>),
}

/// Runs `$body` with `$holds` the comparison with the bound, compiled for each on its own.
macro_rules! by_bound {
    ($bound:expr, |$holds:ident| $body:expr) => {
        match $bound {
            Bound::Is(with) => { let $holds = move |cell: f64| cell == with; $body }
            Bound::AtMost(with) => { let $holds = move |cell: f64| cell <= with; $body }
            Bound::AtLeast(with) => { let $holds = move |cell: f64| cell >= with; $body }
        }
    };
}

/// How many whole blocks lie before the first with a row for which this gives any bits, in two
/// columns.
#[inline(always)]
fn blocks_without(cells: &[f64], others: &[f64], worth_it: impl Fn(&[f64; BLOCK]) -> bool, bits: impl Fn(f64, f64) -> u64) -> usize {
    let (blocks, others) = (cells.as_chunks::<BLOCK>().0, others.as_chunks::<BLOCK>().0);
    let any = |(cells, others): (&[f64; BLOCK], &[f64; BLOCK])| {
        let mut any = [0; LANES];
        for (cells, others) in cells.as_chunks::<LANES>().0.iter().zip(others.as_chunks::<LANES>().0) {
            for lane in 0..LANES {
                any[lane] |= bits(cells[lane], others[lane]);
            }
        }
        any.into_iter().fold(0, |any, lane| any | lane) != 0
    };
    blocks.iter().zip(others).position(|(cells, others)| worth_it(cells) && any((cells, others))).unwrap_or(blocks.len())
}

impl<'a> Screen<'a> {
    fn of(test: &Test<'a>) -> Screen<'a> {
        Quick::of(test).map_or(Screen::None, Screen::One)
    }

    /// What both parts of a condition need.
    fn and(self, other: Screen<'a>) -> Screen<'a> {
        match (self, other) {
            (Screen::One(one), Screen::One(other) | Screen::Both(other, _)) => Screen::Both(one, other),
            (Screen::None, other) | (Screen::Either(..), other @ (Screen::One(_) | Screen::Both(..))) => other,
            (screen, _) => screen,
        }
    }

    fn or(self, other: Screen<'a>) -> Screen<'a> {
        match (self, other) {
            (Screen::One(one), Screen::One(other)) => Screen::Either(one, other),
            _ => Screen::None,
        }
    }

    /// How many rows from this one on can't match, whole blocks of them.
    fn skip(&self, from: usize, looked: &mut u64) -> usize {
        let (blocks, cells) = match *self {
            Screen::None => return 0,
            Screen::One(Quick { cells, bound }) => {
                let blocks = cells[from..].as_chunks::<BLOCK>().0;
                (by_bound!(bound, |holds| blocks.iter().position(|block| any(block, holds))).unwrap_or(blocks.len()), 1)
            },
            Screen::Both(one, other) => {
                let (cells, others) = (&one.cells[from..], &other.cells[from..]);
                (by_bound!(one.bound, |one| by_bound!(other.bound, |other| blocks_without(cells, others, |cells| any(cells, one), |cell, another| all_bits(one(cell)) & all_bits(other(another))))), 2)
            }
            Screen::Either(one, other) => {
                let (cells, others) = (&one.cells[from..], &other.cells[from..]);
                (by_bound!(one.bound, |one| by_bound!(other.bound, |other| blocks_without(cells, others, |_| true, |cell, another| all_bits(one(cell)) | all_bits(other(another))))), 2)
            }
        };
        *looked += (blocks * BLOCK * cells) as u64;
        blocks * BLOCK
    }
}

/// The steps from one on, which leave one more on the pile, while they are put together.
struct Part<'a> {
    begins: usize,
    /// How high they pile up.
    height: usize,
    /// The one row it can hold for, or none, where an entry of the row index says so.
    only: Option<Option<u32>>,
    /// Whether it begins with a comparison that few rows match.
    rare: bool,
    screen: Screen<'a>,
}

/// The steps as they are put together.
struct Steps<'a> {
    steps: Vec<Step<'a>>,
    parts: Vec<Part<'a>>,
}

impl<'a> Steps<'a> {
    fn test(&mut self, test: Test<'a>, only: Option<Option<u32>>) {
        self.parts.push(Part { begins: self.steps.len(), height: 1, only, rare: test.rare(), screen: Screen::of(&test) });
        self.steps.push(Step::Test(test, Join::New));
    }

    /// Joins the last two parts, or says that there is only one.
    fn join(&mut self, and: bool) -> bool {
        let (Some(mut second), Some(mut first)) = (self.parts.pop(), self.parts.pop()) else { return false };
        // The comparison that few rows match goes first, so that most blocks need no other.
        if and && second.rare && !first.rare {
            let (begins, middle) = (first.begins, second.begins);
            self.steps[begins..].rotate_left(middle - begins);
            std::mem::swap(&mut first, &mut second);
            (first.begins, second.begins) = (begins, begins + self.steps.len() - middle);
        }
        let height = match &mut self.steps[second.begins..] {
            // A comparison alone needs no place of its own on the pile.
            [Step::Test(test, join)] => {
                *join = if and { Join::And } else { Join::Or };
                // To find that all match costs as much as to compare numbers.
                if and || matches!(test.check, Check::Text(_)) {
                    self.steps.insert(second.begins, if and { Step::SkipIfNone(1) } else { Step::SkipIfAll(1) });
                }
                first.height
            }
            many => {
                let skipped = many.len() + 1;
                self.steps.insert(second.begins, if and { Step::SkipIfNone(skipped) } else { Step::SkipIfAll(skipped) });
                self.steps.push(if and { Step::And } else { Step::Or });
                first.height.max(second.height + 1)
            }
        };
        let only = if and { first.only.or(second.only) } else { None };
        let screen = if and { first.screen.and(second.screen) } else { first.screen.or(second.screen) };
        self.parts.push(Part { begins: first.begins, height, only, rare: and && first.rare, screen });
        true
    }
}

enum Program<'a> {
    One(Test<'a>),
    /// Two comparisons, joined by an `And` or an `Or`, as many conditions are: nothing to put together.
    Two { one: Test<'a>, other: Test<'a>, join: Join },
    Many { steps: Vec<Step<'a>>, pile: Vec<Mask>, screen: Screen<'a> },
}

impl Program<'_> {
    /// Which of these rows match, a block at most, or `None` if none does.
    fn matches<'m>(&'m mut self, rows: Range<usize>, own: &'m mut Mask, looked: &mut u64) -> Option<&'m [u64]> {
        let count = rows.len();
        let (any, mask) = match self {
            Program::One(test) => {
                *looked += count as u64;
                (test.fill(rows, own, Join::New), &*own)
            }
            Program::Two { one, other, join } => {
                *looked += 2 * count as u64;
                one.fill(rows.clone(), own, Join::New);
                (other.fill(rows, own, *join), &*own)
            }
            Program::Many { steps, pile, .. } => (work_through(steps, pile, rows, looked), &pile[0]),
        };
        if any { Some(&mask[..count]) } else { None }
    }

    /// Calls `found` with each block that has a match, by its first row, and which of its rows
    /// match, until it says to stop.
    fn each_block(&mut self, mut from: usize, rows: usize, looked: &mut u64, mut found: impl FnMut(u32, &[u64]) -> bool) {
        let mut own = [0; BLOCK];
        let screen = match self {
            Program::One(_) => Screen::None,
            Program::Two { one, other, join: Join::Or } => Screen::of(one).or(Screen::of(other)),
            Program::Two { one, other, .. } => Screen::of(one).and(Screen::of(other)),
            Program::Many { screen, .. } => *screen,
        };
        while from < rows {
            from += screen.skip(from, looked);
            let to = rows.min(from + BLOCK);
            if from < to && self.matches(from..to, &mut own, looked).is_some_and(|mask| found(from as u32, mask)) {
                return;
            }
            from = to;
        }
    }
}

/// A condition worked out for a table's rows as they are.
pub struct Search<'a> {
    program: Program<'a>,
    rows: u32,
    /// The one row it can hold for, or none, where an entry of the row index says so.
    only: Option<Option<u32>>,
    looked: u64,
}

impl<'a> Search<'a> {
    /// The condition for these rows. Refused where it names a column the table doesn't have, compares
    /// one with a value of another type, or isn't put together as one.
    pub fn new(contents: &'a Contents, condition: &[Term<'a>], texts: Option<&'a Texts>) -> Result<Search<'a>, TableError> {
        let search = |program, only| Search { program, rows: contents.rows(), only, looked: 0 };
        if condition.len() > TERMS_LIMIT {
            return Err(refused(TableErrorKind::Other, format!("a condition can't have more than {TERMS_LIMIT} comparisons and joins")));
        }
        let work_out = |column: ColumnBy<'a>, comparison, against| -> Result<(&'a [f64], Meant<'a>, Option<Option<u32>>), TableError> {
            let column = column.find(contents)?;
            let meant = work_out(contents, column, comparison, against, texts)?;
            let only = match meant {
                Meant::One(Check::Is(entry)) if contents.shape().row_index() == Some(column) => Some(contents.row_with(entry)),
                _ => None,
            };
            Ok((contents.column(column), meant, only))
        };
        // One comparison, or two, are worked out without a list of steps.
        match *condition {
            [Term::Test { column, comparison, against }] => {
                if let (cells, Meant::One(check), only) = work_out(column, comparison, against)? {
                    return Ok(search(Program::One(Test { cells, check }), only));
                }
            }
            [Term::Test { column, comparison, against }, Term::Test { column: second, comparison: compared, against: with }, join @ (Term::And | Term::Or)] => {
                if let ((cells, Meant::One(check), only), (others, Meant::One(second), of_second)) = (work_out(column, comparison, against)?, work_out(second, compared, with)?) {
                    let (mut one, mut other) = (Test { cells, check }, Test { cells: others, check: second });
                    let and = join == Term::And;
                    if and && other.rare() && !one.rare() {
                        std::mem::swap(&mut one, &mut other);
                    }
                    let (join, only) = if and { (Join::And, only.or(of_second)) } else { (Join::Or, None) };
                    return Ok(search(Program::Two { one, other, join }, only));
                }
            }
            _ => {}
        }
        // A comparison is one step, and a join at most two.
        let mut put = Steps { steps: Vec::with_capacity(condition.len() * 2), parts: Vec::with_capacity(condition.len() / 2 + 1) };
        for term in condition {
            match *term {
                Term::Test { column, comparison, against } => {
                    let (cells, meant, only) = work_out(column, comparison, against)?;
                    match meant {
                        Meant::One(check) => put.test(Test { cells, check }, only),
                        Meant::AnyOf(words) => {
                            for (at, word) in words.into_iter().enumerate() {
                                put.test(Test { cells, check: Check::Is(word) }, None);
                                if at > 0 {
                                    put.join(false);
                                }
                            }
                        }
                    }
                }
                Term::And | Term::Or => {
                    if !put.join(*term == Term::And) {
                        return Err(refused(TableErrorKind::Other, "a condition joins two others, and there is only one"));
                    }
                }
            }
        }
        let [Part { height, only, screen, .. }] = put.parts[..] else {
            return Err(refused(TableErrorKind::Other, "a condition is one comparison, or several joined by `and` and `or`"));
        };
        Ok(search(Program::Many { steps: put.steps, pile: vec![[0; BLOCK]; height], screen }, only))
    }

    /// The first row that matches, from this one on.
    pub fn first(&mut self, from: u32) -> Option<u32> {
        if from >= self.rows {
            return None;
        }
        if let Some(only) = self.only {
            return only.filter(|&row| row >= from && self.holds(row));
        }
        match &mut self.program {
            Program::One(test) => {
                let found = test.first(from as usize);
                self.looked += u64::from(found.unwrap_or(self.rows) - from);
                found
            }
            many => {
                let mut first = None;
                many.each_block(from as usize, self.rows as usize, &mut self.looked, |from, mask| {
                    first = mask.iter().position(|&row| row != 0).map(|at| from + at as u32);
                    true
                });
                first
            }
        }
    }

    /// Every row that matches, in order.
    pub fn all(&mut self) -> Vec<u32> {
        if self.only.is_some() {
            return self.first(0).into_iter().collect();
        }
        match &mut self.program {
            Program::One(test) => {
                self.looked += u64::from(self.rows);
                test.all()
            }
            many => {
                let mut found = Vec::new();
                many.each_block(0, self.rows as usize, &mut self.looked, |from, mask| {
                    found.extend(mask.iter().zip(from..).filter(|(&row, _)| row != 0).map(|(_, row)| row));
                    false
                });
                found
            }
        }
    }

    /// How many rows match.
    pub fn count(&mut self) -> u32 {
        if self.only.is_some() {
            return self.first(0).map_or(0, |_| 1);
        }
        match &mut self.program {
            Program::One(test) => {
                self.looked += u64::from(self.rows);
                test.count()
            }
            many => {
                let mut count = 0;
                many.each_block(0, self.rows as usize, &mut self.looked, |_, mask| {
                    count += mask.iter().map(|row| row & 1).sum::<u64>() as u32;
                    false
                });
                count
            }
        }
    }

    /// Whether a row there is matches.
    pub fn holds(&mut self, row: u32) -> bool {
        if let Program::One(Test { cells, check }) = &mut self.program {
            self.looked += 1;
            let cell = cells[row as usize];
            return by_check!(check, |holds| holds(cell), |text| text.holds(cell));
        }
        self.program.matches(row as usize..row as usize + 1, &mut [0; BLOCK], &mut self.looked).is_some()
    }

    /// How many cells it has compared.
    pub fn looked(&self) -> u64 {
        self.looked
    }
}

/// Leaves which of these rows match lowest on the pile, and says whether any does.
fn work_through(steps: &mut [Step<'_>], pile: &mut [Mask], rows: Range<usize>, looked: &mut u64) -> bool {
    let cells = rows.len();
    // Whether a row on top of the pile matches.
    let (mut at, mut height, mut any) = (0, 0, false);
    while let Some(step) = steps.get_mut(at) {
        at += 1;
        match step {
            Step::Test(test, join) => {
                height += usize::from(*join == Join::New);
                any = test.fill(rows.clone(), &mut pile[height - 1], *join);
                *looked += cells as u64;
            }
            Step::SkipIfNone(steps) => at += if any { 0 } else { *steps },
            Step::SkipIfAll(steps) => at += if any && pile[height - 1][..cells].iter().fold(!0, |all, row| all & row) != 0 { *steps } else { 0 },
            Step::And | Step::Or => {
                height -= 1;
                let (below, top) = pile.split_at_mut(height);
                let (below, top) = (&mut below[height - 1], &top[0]);
                let and = matches!(step, Step::And);
                below[..cells].iter_mut().zip(top).for_each(|(row, other)| *row = if and { *row & other } else { *row | other });
                any = below[..cells].iter().fold(0, |any, row| any | row) != 0;
            }
        }
    }
    any
}

/// What a comparison means for a column's numbers.
enum Meant<'a> {
    One(Check<'a>),
    /// Any of these words of an enum, at least two.
    AnyOf(Vec<f64>),
}

fn work_out<'a>(contents: &'a Contents, column: u32, comparison: Comparison, against: Against<'a>, texts: Option<&'a Texts>) -> Result<Meant<'a>, TableError> {
    let Column { ty, label, words, .. } = &contents.shape().columns()[column as usize];
    let wrong = |why: String| Err(refused(TableErrorKind::WrongType, format!("column \"{label}\" holds {ty}, {why}")));
    if comparison == Comparison::IsEmpty {
        return Ok(Meant::One(Check::Empty));
    }
    let ordered = matches!(comparison, Comparison::Below | Comparison::AtMost | Comparison::Above | Comparison::AtLeast);
    if ordered && matches!(ty, Type::Bool | Type::Object(_) | Type::Class(_)) {
        return wrong("which isn't more or less than another".to_string());
    }
    if comparison == Comparison::Contains && *ty != Type::String {
        return wrong("and only a String contains a text".to_string());
    }
    match (ty, against) {
        (Type::String, Against::Text(with)) => Ok(Meant::One(texts.map_or(Check::Never, |texts| text_check(contents, comparison, with, texts)))),
        (Type::Enum(_), Against::Text(word)) => {
            let Some(texts) = texts else { return Ok(Meant::One(Check::Never)) };
            // An enum whose words nobody named is any text.
            if words.is_empty() {
                return Ok(Meant::One(text_check(contents, comparison, word, texts)));
            }
            let Some(at) = words.iter().position(|&own| texts.text(own) == Some(word)) else {
                return wrong(format!("and \"{word}\" is none of its words"));
            };
            let words = match comparison {
                Comparison::Is => return Ok(Meant::One(Check::Is(words[at]))),
                Comparison::IsNot => return Ok(Meant::One(Check::IsNot(words[at]))),
                Comparison::Below => &words[..at],
                Comparison::AtMost => &words[..=at],
                Comparison::Above => &words[at + 1..],
                Comparison::AtLeast => &words[at..],
                Comparison::Contains | Comparison::IsEmpty => unreachable!("answered above"),
            };
            Ok(match words {
                [] => Meant::One(Check::Never),
                &[word] => Meant::One(Check::Is(word)),
                words => Meant::AnyOf(words.to_vec()),
            })
        }
        (ty, Against::Number(kind, value)) if fits(ty, kind) => Ok(Meant::One(match comparison {
            Comparison::Is => Check::Is(value),
            Comparison::IsNot if value.is_nan() => Check::Filled,
            Comparison::IsNot => Check::IsNot(value),
            Comparison::Below => Check::Below(value),
            Comparison::AtMost => Check::AtMost(value),
            Comparison::Above => Check::Above(value),
            Comparison::AtLeast => Check::AtLeast(value),
            Comparison::Contains | Comparison::IsEmpty => unreachable!("answered above"),
        })),
        (_, Against::Number(kind, value)) => wrong(format!("and {value} is of type {kind:?}")),
        (_, Against::Text(text)) => wrong(format!("and \"{text}\" is a String")),
        (_, Against::Nothing) => wrong("and is compared with nothing".to_string()),
    }
}

fn text_check<'a>(contents: &Contents, comparison: Comparison, with: &'a str, texts: &'a Texts) -> Check<'a> {
    match (comparison, texts.find(with)) {
        (Comparison::Is, Some(place)) => Check::Is(place),
        // A text the run doesn't have is in no cell.
        (Comparison::Is, None) => Check::Never,
        (Comparison::IsNot, Some(place)) => Check::IsNot(place),
        (Comparison::IsNot, None) => Check::Filled,
        _ => {
            let known = if contents.rows() as usize >= texts.len() / 8 { vec![0; texts.len()] } else { Vec::new() };
            Check::Text(Box::new(TextCheck { comparison, with, texts, known }))
        }
    }
}

fn fits(ty: &Type, kind: ValueKind) -> bool {
    match ty {
        Type::Int => kind == ValueKind::Int,
        Type::Float => matches!(kind, ValueKind::Int | ValueKind::Float),
        Type::Bool => kind == ValueKind::Bool,
        Type::Time => kind == ValueKind::Time,
        Type::Length => kind == ValueKind::Length,
        Type::Speed => kind == ValueKind::Speed,
        Type::Share => kind == ValueKind::Share,
        Type::Angle => kind == ValueKind::Angle,
        Type::Object(_) => kind == ValueKind::Object,
        Type::Class(_) => kind == ValueKind::Class,
        Type::String | Type::Enum(_) | Type::Function | Type::List(_) | Type::Table => false,
    }
}

// ---------- Figures ----------

/// A figure of a column's cells, `None` where all are empty. Refused for a column whose values
/// aren't amounts. The mean of times is rounded to a whole millisecond, as a time is.
pub fn figure(contents: &Contents, column: ColumnBy<'_>, figure: ColumnFigure) -> Result<Option<f64>, TableError> {
    let place = column.find(contents)?;
    let Column { ty, label, .. } = &contents.shape().columns()[place as usize];
    if !matches!(ty, Type::Int | Type::Float | Type::Time | Type::Length | Type::Speed | Type::Share | Type::Angle) {
        return Err(refused(TableErrorKind::WrongType, format!("column \"{label}\" holds {ty}, which can't be added up or compared")));
    }
    let cells = contents.column(place);
    let filled = count_where(cells, |cell| !cell.is_nan());
    if filled == 0 {
        return Ok(None);
    }
    // Eight running at once, always the same eight, so that every machine rounds alike.
    let run = |begin: f64, add: fn(f64, f64) -> f64| {
        let (eights, rest) = cells.as_chunks::<8>();
        let mut lanes = [begin; 8];
        for eight in eights {
            lanes.iter_mut().zip(eight).for_each(|(lane, &cell)| *lane = add(*lane, cell));
        }
        lanes.iter_mut().zip(rest).for_each(|(lane, &cell)| *lane = add(*lane, cell));
        lanes.into_iter().fold(begin, add)
    };
    let sum = || run(0.0, |sum, cell| if cell.is_nan() { sum } else { sum + cell });
    Ok(Some(match figure {
        ColumnFigure::Sum => sum(),
        ColumnFigure::Min => run(f64::INFINITY, |least, cell| if cell < least { cell } else { least }),
        ColumnFigure::Max => run(f64::NEG_INFINITY, |most, cell| if cell > most { cell } else { most }),
        ColumnFigure::Mean => {
            let mean = sum() / f64::from(filled);
            if *ty == Type::Time { mean.round() } else { mean }
        }
    }))
}

// ---------- Sorting ----------

/// The rows' places in the order these columns give, the first deciding before the second: rows
/// alike stay in the order they are in, and empty cells come last either way. A text goes by the
/// alphabet, an object and a class by their names, and an enum by the order of its words.
/// `object_name` names an object, which a table knows only by its id.
pub fn order<'n>(contents: &Contents, by: &[SortBy<'_>], texts: Option<&Texts>, object_name: &dyn Fn(u32) -> Option<&'n str>) -> Result<Vec<u32>, TableError> {
    let keys = by.iter().map(|by| sort_keys(contents, by, texts, object_name)).collect::<Result<Vec<_>, _>>()?;
    match &keys[..] {
        [] => Err(refused(TableErrorKind::Other, "there is no column to sort by")),
        [keys] => {
            let mut order: Vec<(u64, u32)> = keys.iter().copied().zip(0..).collect();
            // The place decides between two alike, so nothing has to keep their order.
            order.sort_unstable();
            Ok(order.into_iter().map(|(_, row)| row).collect())
        }
        keys => {
            let mut order: Vec<u32> = (0..contents.rows()).collect();
            order.sort_by(|&a, &b| keys.iter().map(|keys| keys[a as usize].cmp(&keys[b as usize])).find(|order| order.is_ne()).unwrap_or(Ordering::Equal));
            Ok(order)
        }
    }
}

/// A number for each row whose order is the one the column gives.
fn sort_keys<'n>(contents: &Contents, by: &SortBy<'_>, texts: Option<&Texts>, object_name: &dyn Fn(u32) -> Option<&'n str>) -> Result<Vec<u64>, TableError> {
    let place = by.column.find(contents)?;
    let Column { ty, label, words, .. } = &contents.shape().columns()[place as usize];
    let cells = contents.column(place);
    let keys = |key: &dyn Fn(f64) -> u64| cells.iter().map(|&cell| if cell.is_nan() { u64::MAX } else if by.descending { !key(cell) - 1 } else { key(cell) }).collect();
    let ranked = |name: &dyn Fn(f64) -> Option<String>| {
        let mut distinct: Vec<f64> = cells.iter().copied().filter(|cell| !cell.is_nan()).collect();
        distinct.sort_unstable_by(f64::total_cmp);
        distinct.dedup();
        let mut named: Vec<(f64, Option<String>)> = distinct.into_iter().map(|value| (value, name(value))).collect();
        named.sort_by(|(_, a), (_, b)| match (a, b) {
            (Some(a), Some(b)) => alphabetical(a, b),
            (a, b) => a.is_none().cmp(&b.is_none()),
        });
        let ranks: HashMap<u64, u64> = named.iter().zip(0..).map(|((value, _), rank)| (value.to_bits(), rank)).collect();
        keys(&|cell| ranks[&cell.to_bits()])
    };
    let text = |value: f64| texts.and_then(|texts| texts.text(value)).map(str::to_string);
    Ok(match ty {
        // A number's bits in order: those below 0 the other way round, before the others.
        Type::Int | Type::Float | Type::Bool | Type::Time | Type::Length | Type::Speed | Type::Share | Type::Angle => keys(&|cell| {
            let bits = cell.to_bits();
            if cell < 0.0 { !bits } else { bits | 1 << 63 }
        }),
        Type::Enum(_) if !words.is_empty() => keys(&|cell| words.iter().position(|&word| word == cell).unwrap_or(words.len()) as u64),
        Type::String | Type::Enum(_) => ranked(&text),
        Type::Class(_) => ranked(&|class| contents.shape().classes().name(class as u32).map(str::to_string)),
        Type::Object(_) => ranked(&|object| object_name(object as u32).map(str::to_string)),
        Type::Function | Type::List(_) | Type::Table => return Err(refused(TableErrorKind::WrongType, format!("column \"{label}\" holds {ty}, which has no order"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{ClassTree, Shape, EMPTY};
    use rand::{rngs::StdRng, Rng, SeedableRng};
    use std::sync::Arc;

    const TEXTS: [&str; 8] = ["", "open", "Done", "begun", "Ärmel", "apple", "Bolt", "bolt"];
    /// Words of an enum, in an order that is neither their texts' nor the alphabet's.
    const WORDS: [f64; 3] = [3.0, 1.0, 2.0];

    fn texts() -> Texts {
        Texts::new(&TEXTS.map(String::from))
    }

    /// One column of each type that can be compared, no row index.
    fn shape() -> Arc<Shape> {
        let classes = ClassTree { names: ["MU", "Lid", "Body"].map(String::from).to_vec(), parents: vec![None, Some(0), Some(0)], mu_kinds: vec![0], objects: Vec::new() };
        let types = [Type::Int, Type::Float, Type::Bool, Type::Time, Type::Length, Type::Object(None), Type::Class(None), Type::String, Type::Enum("Status".into())];
        let mut columns: Vec<Column> = types.into_iter().map(|ty| Column::named(format!("{ty}"), ty)).collect();
        columns[8].words = WORDS.to_vec();
        Shape::new(columns, None, Arc::new(classes)).unwrap()
    }

    fn cell(random: &mut StdRng, column: u32) -> f64 {
        if random.random_range(0..6) == 0 {
            return EMPTY;
        }
        match column {
            2 => f64::from(random.random_range(0..2)),
            5 | 6 => f64::from(random.random_range(0..3)),
            7 => f64::from(random.random_range(0..8)),
            8 => WORDS[random.random_range(0..3)],
            1 | 4 => f64::from(random.random_range(-4..5)) * 0.5,
            _ => f64::from(random.random_range(0..5)),
        }
    }

    const NUMBERS: [Comparison; 6] = [Comparison::Is, Comparison::IsNot, Comparison::Below, Comparison::AtMost, Comparison::Above, Comparison::AtLeast];

    /// What a comparison means, said as plainly as can be.
    fn plainly(column: u32, cell: f64, comparison: Comparison, against: Against<'_>) -> bool {
        if cell.is_nan() {
            return comparison == Comparison::IsEmpty;
        }
        let order = match against {
            Against::Nothing => return false,
            Against::Number(_, with) => cell.partial_cmp(&with).unwrap(),
            Against::Text(with) if column == 8 => {
                let place = |text: &str| WORDS.iter().position(|&word| TEXTS[word as usize] == text).unwrap();
                place(TEXTS[cell as usize]).cmp(&place(with))
            }
            Against::Text(with) => {
                let own = TEXTS[cell as usize];
                if comparison == Comparison::Contains {
                    return own.contains(with);
                }
                (own.to_lowercase(), own).cmp(&(with.to_lowercase(), with))
            }
        };
        match comparison {
            Comparison::Is => order.is_eq(),
            Comparison::IsNot => order.is_ne(),
            Comparison::Below => order.is_lt(),
            Comparison::AtMost => order.is_le(),
            Comparison::Above => order.is_gt(),
            Comparison::AtLeast => order.is_ge(),
            Comparison::Contains | Comparison::IsEmpty => false,
        }
    }

    /// A comparison some column can have, all alike likely.
    fn test(random: &mut StdRng) -> (u32, Comparison, Against<'static>) {
        let column = random.random_range(0..9);
        let comparison = match column {
            _ if random.random_range(0..8) == 0 => return (column, Comparison::IsEmpty, Against::Nothing),
            2 | 5 | 6 => NUMBERS[random.random_range(0..2)],
            7 if random.random_range(0..4) == 0 => Comparison::Contains,
            _ => NUMBERS[random.random_range(0..6)],
        };
        let value = loop {
            let value = cell(random, column);
            if !value.is_nan() {
                break value;
            }
        };
        let kind = [ValueKind::Int, ValueKind::Float, ValueKind::Bool, ValueKind::Time, ValueKind::Length, ValueKind::Object, ValueKind::Class];
        let against = match column {
            7 if random.random_range(0..5) == 0 => Against::Text("no cell has it"),
            7 | 8 => Against::Text(TEXTS[value as usize]),
            _ => Against::Number(kind[column as usize], value),
        };
        (column, comparison, against)
    }

    /// Every comparison, alone and joined, on tables of lengths around a block's, some with rows taken
    /// from the front: against a plain loop.
    #[test]
    fn a_search_finds_what_a_plain_loop_does() {
        let (texts, shape) = (texts(), shape());
        let mut random = StdRng::seed_from_u64(447);
        for round in 0..6_000 {
            let rows = [0, 1, 7, 8, 9, 63, 64, 65, 72, 127, 128, 129, 200][round % 13];
            let cells: Vec<f64> = (0..rows * 9).map(|at| cell(&mut random, at % 9)).collect();
            let contents = Contents::new(shape.clone(), &cells).unwrap();
            let count = random.random_range(1..6);
            let mut condition = Vec::new();
            let mut pile: Vec<Vec<bool>> = Vec::new();
            for at in 0..count {
                let (column, comparison, against) = test(&mut random);
                let by = if random.random() { ColumnBy::Place(column) } else { ColumnBy::Name(["Int", "Float", "Bool", "Time", "Length", "Object", "Class", "String", "Status"][column as usize]) };
                condition.push(Term::Test { column: by, comparison, against });
                pile.push(contents.column(column).iter().map(|&cell| plainly(column, cell, comparison, against)).collect());
                // Joined at once, or left for later, so that conditions lean either way.
                while pile.len() > 1 && (at == count - 1 || random.random()) {
                    let (other, one) = (pile.pop().unwrap(), pile.pop().unwrap());
                    let and = random.random();
                    condition.push(if and { Term::And } else { Term::Or });
                    pile.push(one.iter().zip(&other).map(|(&one, &other)| if and { one && other } else { one || other }).collect());
                }
            }
            let expected: Vec<u32> = (0..).zip(&pile[0]).filter(|(_, &holds)| holds).map(|(row, _)| row).collect();
            let mut search = Search::new(&contents, &condition, Some(&texts)).unwrap();
            assert_eq!(search.all(), expected, "{condition:?} in {rows} rows");
            assert_eq!(search.count() as usize, expected.len(), "{condition:?} in {rows} rows");
            for from in [0, 1, 63, 64, 65, rows / 2, rows.saturating_sub(1), rows, rows + 1] {
                assert_eq!(search.first(from), expected.iter().copied().find(|&row| row >= from), "{condition:?} in {rows} rows from {from}");
            }
        }
    }

    #[test]
    fn a_match_is_found_at_every_place_of_a_long_table() {
        let shape = Shape::new(vec![Column::named("Order", Type::Int), Column::named("Open", Type::Bool)], None, Arc::default()).unwrap();
        for rows in [1u32, 8, 64, 130, 300] {
            for at in 0..rows {
                let cells: Vec<f64> = (0..rows).flat_map(|row| [f64::from(row), f64::from(u8::from(row == at))]).collect();
                let contents = Contents::new(shape.clone(), &cells).unwrap();
                let open = Term::Test { column: ColumnBy::Place(1), comparison: Comparison::Is, against: Against::Number(ValueKind::Bool, 1.0) };
                let some = Term::Test { column: ColumnBy::Place(0), comparison: Comparison::AtLeast, against: Against::Number(ValueKind::Int, 0.0) };
                for condition in [&[open][..], &[some, open, Term::And]] {
                    let mut search = Search::new(&contents, condition, None).unwrap();
                    assert_eq!((search.first(0), search.first(at), search.first(at + 1), search.count()), (Some(at), Some(at), None, 1));
                }
            }
        }
    }

    /// An entry of the row index leaves one row to look at, whatever else is asked of it.
    #[test]
    fn an_entry_of_the_row_index_is_looked_up() {
        let shape = Shape::new(vec![Column::named("Order", Type::Int), Column::named("Pieces", Type::Int)], Some(0), Arc::default()).unwrap();
        let cells: Vec<f64> = (0..1_000).flat_map(|row| [f64::from(row * 3), f64::from(row)]).collect();
        let contents = Contents::new(shape, &cells).unwrap();
        let order = |number: i32| Term::Test { column: ColumnBy::Name("Order"), comparison: Comparison::Is, against: Against::Number(ValueKind::Int, f64::from(number)) };
        let pieces = |comparison, count: i32| Term::Test { column: ColumnBy::Name("Pieces"), comparison, against: Against::Number(ValueKind::Int, f64::from(count)) };
        let find = |condition: &[Term<'_>], from: u32| {
            let mut search = Search::new(&contents, condition, None).unwrap();
            let found = search.first(from);
            let looked = search.looked();
            assert_eq!(search.all().first().copied(), search.first(0));
            (found, looked <= 8)
        };
        assert_eq!(find(&[order(2_700)], 0), (Some(900), true));
        assert_eq!(find(&[order(2_700)], 901), (None, true));
        assert_eq!(find(&[order(2_701)], 0), (None, true));
        assert_eq!(find(&[pieces(Comparison::Above, 5), order(2_700), Term::And], 0), (Some(900), true));
        assert_eq!(find(&[order(2_700), pieces(Comparison::Below, 5), Term::And], 0), (None, true));
        assert_eq!(find(&[order(2_700), pieces(Comparison::Is, 5), Term::Or], 0), (Some(5), false), "either may hold for other rows");
    }

    #[test]
    fn what_makes_no_condition_is_refused() {
        let (texts, shape) = (texts(), shape());
        let contents = Contents::none(shape);
        let test = |column: &'static str, comparison, against| Term::Test { column: ColumnBy::Name(column), comparison, against };
        let refused = |condition: &[Term<'_>]| Search::new(&contents, condition, Some(&texts)).err().map(|error| (error.kind, error.reason));
        let int = Against::Number(ValueKind::Int, 5.0);
        let is = Comparison::Is;
        let wrong = |why: &str| Some((TableErrorKind::WrongType, why.to_string()));
        assert_eq!(refused(&[test("Float", is, int)]), None, "a whole number is one with a fraction too");
        assert_eq!(refused(&[test("Statsu", is, int)]), Some((TableErrorKind::NoColumn, "there is no column \"Statsu\"".into())));
        assert_eq!(refused(&[Term::Test { column: ColumnBy::Place(9), comparison: is, against: int }]), Some((TableErrorKind::NoColumn, "there is no column #10, only 9".into())));
        assert_eq!(refused(&[test("Time", is, int)]), wrong("column \"Time\" holds Time, and 5 is of type Int"));
        assert_eq!(refused(&[test("Int", is, Against::Text("5"))]), wrong("column \"Int\" holds Int, and \"5\" is a String"));
        assert_eq!(refused(&[test("Status", is, Against::Text("opne"))]), wrong("column \"Status\" holds Status, and \"opne\" is none of its words"));
        assert_eq!(refused(&[test("Class", Comparison::Below, Against::Number(ValueKind::Class, 1.0))]), wrong("column \"Class\" holds Class, which isn't more or less than another"));
        assert_eq!(refused(&[test("Status", Comparison::Contains, Against::Text("op"))]), wrong("column \"Status\" holds Status, and only a String contains a text"));
        for condition in [&[][..], &[Term::And], &[test("Int", is, int), Term::Or], &[test("Int", is, int), test("Int", is, int)]] {
            assert_eq!(refused(condition).map(|(kind, _)| kind), Some(TableErrorKind::Other), "{condition:?}");
        }
        assert!(refused(&vec![test("Int", is, int); TERMS_LIMIT + 1]).is_some());
    }

    #[test]
    fn figures_leave_empty_cells_out() {
        let columns = vec![Column::named("Pieces", Type::Int), Column::named("Time", Type::Time), Column::named("Kind", Type::String), Column::named("Nothing", Type::Float)];
        let shape = Shape::new(columns, None, Arc::default()).unwrap();
        for rows in [3u32, 8, 21, 1_000] {
            let cells: Vec<f64> = (0..rows).flat_map(|row| [if row % 3 == 0 { EMPTY } else { f64::from(row) - 4.0 }, f64::from(row % 2), 1.0, EMPTY]).collect();
            let contents = Contents::new(shape.clone(), &cells).unwrap();
            let filled: Vec<f64> = contents.column(0).iter().copied().filter(|cell| !cell.is_nan()).collect();
            let of = |column, which| figure(&contents, ColumnBy::Name(column), which).unwrap();
            let sum: f64 = filled.iter().sum();
            assert_eq!([ColumnFigure::Sum, ColumnFigure::Min, ColumnFigure::Max, ColumnFigure::Mean].map(|which| of("Pieces", which).unwrap()), [sum, -3.0, *filled.last().unwrap(), sum / filled.len() as f64]);
            assert_eq!(of("Time", ColumnFigure::Mean).unwrap().fract(), 0.0, "a time is in whole milliseconds");
            assert_eq!(of("Nothing", ColumnFigure::Sum), None);
            assert_eq!(figure(&contents, ColumnBy::Name("Kind"), ColumnFigure::Min).unwrap_err().kind, TableErrorKind::WrongType);
        }
    }

    #[test]
    fn rows_are_ordered_as_their_columns_say() {
        let (texts, shape) = (texts(), shape());
        let mut random = StdRng::seed_from_u64(1);
        let names = ["Press", "anvil", "Oven"];
        let object_name = |object: u32| names.get(object as usize).copied();
        // By an object's name, a class's, and a word's place.
        let rank = |column: u32, cell: f64| match column {
            5 => [2, 0, 1][cell as usize],
            6 => [2, 1, 0][cell as usize],
            7 => [0, 6, 5, 2, 7, 1, 3, 4][cell as usize],
            8 => WORDS.iter().position(|&word| word == cell).unwrap() as i64,
            _ => (cell * 2.0) as i64,
        };
        for _ in 0..600 {
            let rows = random.random_range(0..40);
            let cells: Vec<f64> = (0..rows * 9).map(|at| cell(&mut random, at % 9)).collect();
            let contents = Contents::new(shape.clone(), &cells).unwrap();
            let by: Vec<(u32, bool)> = (0..random.random_range(1..4)).map(|_| (random.random_range(0..9), random.random())).collect();
            let mut expected: Vec<u32> = (0..rows).collect();
            expected.sort_by_key(|&row| by.iter().map(|&(column, descending)| contents.cell(column, row).map_or((1, 0), |cell| (0, if descending { -rank(column, cell) } else { rank(column, cell) }))).collect::<Vec<_>>());
            let sort: Vec<SortBy<'_>> = by.iter().map(|&(column, descending)| SortBy { column: ColumnBy::Place(column), descending }).collect();
            assert_eq!(order(&contents, &sort, Some(&texts), &object_name).unwrap(), expected, "{by:?}");
        }
        assert!(order(&Contents::none(shape), &[], None, &object_name).is_err());
    }

    #[test]
    fn numbers_below_nothing_come_before_the_others() {
        let shape = Shape::new(vec![Column::named("A", Type::Float)], None, Arc::default()).unwrap();
        let contents = Contents::new(shape, &[0.0, -1.5, EMPTY, 1e300, -1e300, 2.0, -0.25]).unwrap();
        let sorted = |descending| order(&contents, &[SortBy { column: ColumnBy::Place(0), descending }], None, &|_| None).unwrap();
        assert_eq!(sorted(false), [4, 1, 6, 0, 5, 3, 2]);
        assert_eq!(sorted(true), [3, 5, 0, 6, 1, 4, 2]);
    }
}
