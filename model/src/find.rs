//! Finding and sorting the rows of a model's tables (ADR 0047), as code does those of a run's: by the
//! engine's own search (`crabsim::search`), so that both mean the same by a condition.
//!
//! A condition is text in the form lines use, `Status = open and Due < 8:00:00`:
//!
//! - **A comparison** is a column, `=`, `!=`, `<`, `<=`, `>`, `>=` or `contains`, and a value as the
//!   column's cells are written, or a column and `is empty`. A list's has no column: `> 30s`.
//! - **A column** is its heading, or its place as `#2`. A heading may hold any words, `Load and unload`.
//! - **`and` binds before `or`,** as in lines, and there are no brackets.
//! - **A value goes on to the next `and` or `or`,** so one that holds such a word stands in quotes:
//!   `Name = "Nuts and bolts"`. What would otherwise match no row in silence is refused.

use crate::tables::from_text;
use crate::types::not_a;
use crate::{Model, OpenTable, OwnValue, TableColumn};
use crabsim::attributes::Texts;
use crabsim::search::{self, Against, ColumnBy, Comparison, Search, SortBy, Term, ValueKind};
use crabsim::tables::{Column, Contents, Shape, EMPTY};
use crabsim::{ClassTree, Type};
use std::collections::HashMap;
use std::sync::Arc;

/// How a condition is written, for messages.
const FORM: &str = "a condition is written `Status = open and Due < 8:00:00`: a column, =, !=, <, <=, >, >= or `contains`, and a value, or `Due is empty`, joined by `and` and `or`";
/// The same of a list.
const LIST_FORM: &str = "a condition on a list's values is written `> 30s and <= 2min`: =, !=, <, <=, >, >= or `contains`, and a value, or `is empty`, joined by `and` and `or`";

/// The longer ones first, which begin with the others.
const COMPARISONS: [(&str, Comparison); 6] =
    [("<=", Comparison::AtMost), (">=", Comparison::AtLeast), ("!=", Comparison::IsNot), ("<", Comparison::Below), (">", Comparison::Above), ("=", Comparison::Is)];

// ---------- Reading ----------

/// One comparison of a condition: a column by its place, and the value as it is written.
#[derive(Debug, Clone, PartialEq)]
struct Test {
    column: usize,
    comparison: Comparison,
    value: String,
}

/// The first word of `text`, and what follows it.
fn word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()))
}

fn is_joining(word: &str) -> bool {
    word.eq_ignore_ascii_case("and") || word.eq_ignore_ascii_case("or")
}

/// The comparison `text` begins with, and what follows it.
fn comparison(text: &str) -> Option<(Comparison, &str)> {
    let text = text.trim_start();
    if let Some((sign, comparison)) = COMPARISONS.iter().find(|(sign, _)| text.starts_with(sign)) {
        return Some((*comparison, &text[sign.len()..]));
    }
    let (first, rest) = word(text);
    if first.eq_ignore_ascii_case("contains") {
        return Some((Comparison::Contains, rest));
    }
    let (second, after) = word(rest);
    (first.eq_ignore_ascii_case("is") && second.eq_ignore_ascii_case("empty")).then_some((Comparison::IsEmpty, after))
}

/// What stands between the quotes `text` begins with, a doubled one being one, and what follows it.
/// `None` if it begins with none.
fn quoted(text: &str) -> Option<Result<(String, &str), String>> {
    let quote = text.chars().next().filter(|quote| matches!(quote, '"' | '\''))?;
    let (mut inside, mut rest) = (String::new(), &text[1..]);
    loop {
        let Some(end) = rest.find(quote) else { return Some(Err(format!("no quote closes the one before `{}`", text[1..].trim_end()))) };
        inside.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        match rest.strip_prefix(quote) {
            Some(more) => {
                inside.push(quote);
                rest = more;
            }
            None => return Some(Ok((inside, rest))),
        }
    }
}

/// The value `text` begins with, up to the next `and` or `or`, and what follows it.
fn value(text: &str) -> Result<(String, &str), String> {
    let text = text.trim_start();
    if let Some(quoted) = quoted(text) {
        let (inside, rest) = quoted?;
        let (next, _) = word(rest);
        if !next.is_empty() && !is_joining(next) {
            return Err(format!("`{next}` follows the value \"{inside}\": only `and` or `or` does, and a quote within one is doubled"));
        }
        return Ok((inside, rest));
    }
    let mut end = 0;
    loop {
        let (next, rest) = word(&text[end..]);
        if next.is_empty() || is_joining(next) {
            break;
        }
        if matches!(next, "&&" | "||") {
            return Err(format!("comparisons are joined by `and` and `or`, not `{next}`"));
        }
        end = text.len() - rest.len();
    }
    let value = &text[..end];
    if value.starts_with(['=', '<', '>', '!']) {
        return Err(format!("`{value}` begins with a second comparison: write one of =, !=, <, <=, > and >=, and a value that begins so in quotes"));
    }
    Ok((value.to_string(), &text[end..]))
}

/// The column `text` begins with, and what follows it.
fn column<'t>(table: &OpenTable, text: &'t str, first: bool) -> Result<(usize, &'t str), String> {
    // The longest heading that a comparison follows: one may begin with another, or hold an `and`.
    let headed = table.columns.columns.iter().enumerate().filter_map(|(at, column)| {
        let rest = text.strip_prefix(column.heading.text())?;
        let ends = rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '=' | '<' | '>' | '!'));
        (ends && comparison(rest).is_some()).then_some((at, rest))
    });
    if let Some(found) = headed.min_by_key(|(_, rest)| rest.len()) {
        return Ok(found);
    }
    if let Some(quoted) = quoted(text) {
        let (heading, rest) = quoted?;
        return Ok((table.column(&heading)?, rest));
    }
    if text.starts_with('(') {
        return Err("a condition has no brackets: `and` binds before `or`, so write `A and B or A and C`".into());
    }
    // `Due is not empty`, or `Status is open`.
    let known = table.columns.columns.iter().map(|column| column.heading.text());
    let known = known.filter(|heading| text.strip_prefix(heading).is_some_and(|rest| rest.is_empty() || (rest.starts_with(char::is_whitespace) && word(rest).0.eq_ignore_ascii_case("is"))));
    if let Some(heading) = known.max_by_key(|heading| heading.len()) {
        return Err(format!("a comparison comes after `{heading}`: {FORM}"));
    }
    // What stands before the comparison there is, if any.
    let words = text.char_indices().filter(|&(at, c)| at > 0 && (c.is_whitespace() || matches!(c, '=' | '<' | '>' | '!'))).map(|(at, _)| at);
    let named = words.chain([text.len()]).find(|&at| comparison(&text[at..]).is_some()).map(|at| (&text[..at], &text[at..]));
    let Some((heading, rest)) = named else { return Err(format!("`{}` has no comparison: {FORM}", text.trim_end())) };
    match table.column(heading) {
        Ok(column) => Ok((column, rest)),
        Err(why) if first => Err(why),
        Err(why) => Err(format!("{why}. A value that holds `and` or `or` stands in quotes")),
    }
}

/// A condition's comparisons, groups joined by `or`, those within one by `and`.
fn read(table: &OpenTable, text: &str) -> Result<Vec<Vec<Test>>, String> {
    let (list, form) = (table.is_list(), if table.is_list() { LIST_FORM } else { FORM });
    let (mut groups, mut rest) = (vec![Vec::new()], text.trim());
    if rest.is_empty() {
        return Err(form.into());
    }
    loop {
        let first = groups[0].is_empty();
        let (column, after) = if list { (0, rest) } else { column(table, rest, first)? };
        let Some((comparison, after)) = comparison(after) else {
            return Err(format!("`{}` begins with no comparison: {form}", after.trim()));
        };
        let of = || if list { "the value".to_string() } else { format!("`{}`", table.columns.columns[column].heading.text()) };
        let (value, after) = if comparison == Comparison::IsEmpty { (String::new(), after) } else { value(after)? };
        if value.is_empty() && comparison != Comparison::IsEmpty {
            return Err(format!("{} is compared with nothing: an empty cell is found by `is empty`", of()));
        }
        groups.last_mut().expect("there is one").push(Test { column, comparison, value });
        let (joining, after) = word(after);
        rest = after.trim_start();
        match joining {
            "" => return Ok(groups),
            joining if !is_joining(joining) => return Err(format!("`{joining}` follows `is empty`: only `and` or `or` does")),
            joining if rest.is_empty() => return Err(format!("no comparison follows `{joining}`")),
            joining if joining.eq_ignore_ascii_case("or") => groups.push(Vec::new()),
            _ => {}
        }
    }
}

// ---------- The rows as the engine searches them ----------

/// Names as numbers, in the order they are first met.
#[derive(Default)]
struct Numbered<'t> {
    names: Vec<&'t str>,
    numbers: HashMap<&'t str, u32>,
}

impl<'t> Numbered<'t> {
    fn number(&mut self, name: &'t str) -> f64 {
        let names = &mut self.names;
        f64::from(*self.numbers.entry(name).or_insert_with(|| {
            names.push(name);
            names.len() as u32 - 1
        }))
    }

    fn owned(&self) -> Vec<String> {
        self.names.iter().map(|name| name.to_string()).collect()
    }
}

/// Some of a table's columns as the engine holds a run's.
struct Sheet<'t> {
    contents: Contents,
    texts: Texts,
    objects: Numbered<'t>,
    classes: Numbered<'t>,
}

/// What a value of this type is to a search, where it is a number.
fn value_kind(kind: &Type) -> Option<ValueKind> {
    Some(match kind {
        Type::Int => ValueKind::Int,
        Type::Float => ValueKind::Float,
        Type::Bool => ValueKind::Bool,
        Type::Time => ValueKind::Time,
        Type::Length => ValueKind::Length,
        Type::Speed => ValueKind::Speed,
        Type::Share => ValueKind::Share,
        Type::Angle => ValueKind::Angle,
        _ => return None,
    })
}

impl Model {
    /// The places, from 0, of the rows of `table` that match `condition`, in order. Refused where the
    /// condition isn't one, names a column the table doesn't have, or compares one with what its cells
    /// can't be, so that a mistake is never taken for no match.
    ///
    /// ```
    /// # use serde_json::json;
    /// let file = json!({ "format_version": crabsim_model::FORMAT_VERSION, "instances": [{ "name": "Orders", "class": "Table", "attributes": {
    ///     "columns": [{ "name": "Order", "type": "Int" }, { "name": "Due", "type": "Time" }],
    ///     "rows": [[1, "9h"], [2, "7h"], [3, null]] } }] });
    /// let model = crabsim_model::load(&file.to_string()).unwrap();
    /// let orders = model.open_table("Orders").unwrap();
    /// assert_eq!(model.rows_where(&orders, "Due < 8:00:00 or Due is empty"), Ok(vec![1, 2]));
    /// ```
    pub fn rows_where(&self, table: &OpenTable, condition: &str) -> Result<Vec<usize>, String> {
        let groups = read(table, condition)?;
        let mut places: Vec<usize> = groups.iter().flatten().map(|test| test.column).collect();
        places.sort_unstable();
        places.dedup();
        let sheet = self.sheet(table, &places)?;
        let mut terms = Vec::new();
        for (at, group) in groups.iter().enumerate() {
            for (within, test) in group.iter().enumerate() {
                let place = places.binary_search(&test.column).expect("every column compared is there");
                let against = self.against(&table.columns.columns[test.column], test, &sheet).map_err(|why| if table.is_list() { why } else { format!("column `{}`: {why}", table.columns.columns[test.column].heading.text()) })?;
                terms.push(Term::Test { column: ColumnBy::Place(place as u32), comparison: test.comparison, against });
                if within > 0 {
                    terms.push(Term::And);
                }
            }
            if at > 0 {
                terms.push(Term::Or);
            }
        }
        let mut search = Search::new(&sheet.contents, &terms, Some(&sheet.texts)).map_err(|error| error.reason)?;
        Ok(search.all().into_iter().map(|row| row as usize).collect())
    }

    /// The places, from 0, of the rows of `table` in the order these columns give, the first deciding
    /// before the second: each a column's heading or place, `Due` or `#2`, with ` descending` after it
    /// for the other way round. A list's values are sorted by nothing, or by `descending`. Rows alike
    /// stay in the order they are in, and empty cells come last either way. A text goes by the
    /// alphabet, an object and a class by their names, and an enum by the order of its words.
    pub fn rows_in_order(&self, table: &OpenTable, by: &[impl AsRef<str>]) -> Result<Vec<usize>, String> {
        let mut columns = by.iter().map(|by| sorts_by(table, by.as_ref())).collect::<Result<Vec<_>, _>>()?;
        if table.is_list() && columns.is_empty() {
            columns.push((0, false));
        }
        let places: Vec<usize> = columns.iter().map(|(column, _)| *column).collect();
        if let Some(twice) = places.iter().enumerate().find(|(at, column)| places[..*at].contains(column)).map(|(_, column)| *column) {
            return Err(if table.is_list() { "a list is sorted one way".into() } else { format!("column `{}` is named twice to sort by", table.columns.columns[twice].heading.text()) });
        }
        let sheet = self.sheet(table, &places)?;
        let by: Vec<SortBy<'_>> = columns.iter().zip(0..).map(|(&(_, descending), place)| SortBy { column: ColumnBy::Place(place), descending }).collect();
        let order = search::order(&sheet.contents, &by, Some(&sheet.texts), &|object| sheet.objects.names.get(object as usize).copied()).map_err(|error| error.reason)?;
        Ok(order.into_iter().map(|row| row as usize).collect())
    }

    /// The columns at these places as the engine holds them, with no row index. Refused for a cell that
    /// isn't of its column's type, as a file with problems may have one, since it is neither empty nor
    /// more or less than another.
    fn sheet<'t>(&'t self, table: &'t OpenTable, places: &[usize]) -> Result<Sheet<'t>, String> {
        let (mut texts, mut objects, mut classes) = (Numbered::default(), Numbered::default(), Numbered::default());
        let all = &table.columns.columns;
        let columns: Vec<Column> = places
            .iter()
            .map(|&place| {
                // A list's column has no heading, and a message needs something to call it.
                let label = if table.is_list() { "value" } else { all[place].heading.text() };
                let words = if let Type::Enum(name) = &all[place].kind { self.enum_named(name).map_or(&[][..], |found| &found.words) } else { &[] };
                Column { words: words.iter().map(|word| texts.number(word)).collect(), ..Column::named(label, all[place].kind.clone()) }
            })
            .collect();
        let mut cells = Vec::with_capacity(table.rows.len() * places.len());
        for (row, given) in table.rows.iter().enumerate() {
            let given = match given {
                value if table.is_list() => std::slice::from_ref(value),
                Some(OwnValue::List(cells)) if cells.len() == all.len() => cells,
                _ => return Err(format!("row {} has no cell for each column: correct it first", row + 1)),
            };
            for &place in places {
                let kind = &all[place].kind;
                cells.push(match (&given[place], kind) {
                    (None, _) => EMPTY,
                    (Some(OwnValue::Text(text)), Type::String | Type::Enum(_)) => texts.number(text),
                    // An empty text is no object.
                    (Some(OwnValue::Text(name)), Type::Object(_)) if name.is_empty() => EMPTY,
                    (Some(OwnValue::Text(name)), Type::Object(_)) => objects.number(name),
                    (Some(OwnValue::Text(name)), Type::Class(_)) => classes.number(name),
                    (Some(OwnValue::List(_)), Type::Table | Type::List(_)) => 0.0,
                    (Some(value), kind) => number(value, kind).ok_or_else(|| {
                        let of = if table.is_list() { String::new() } else { format!(", column `{}`", all[place].heading.text()) };
                        format!("row {}{of}: {}: correct it first", row + 1, not_a(kind, &crate::write::own_value(value)))
                    })?,
                });
            }
        }
        let classes_named = ClassTree { parents: vec![None; classes.names.len()], names: classes.owned(), ..ClassTree::default() };
        let twice = |_| "two columns have the same heading: correct that first".to_string();
        let shape = Shape::new(columns, None, Arc::new(classes_named)).map_err(twice)?;
        let contents = Contents::new(shape, &cells).map_err(|_| "its rows make no table: correct them first".to_string())?;
        Ok(Sheet { contents, texts: Texts::new(&texts.owned()), objects, classes })
    }

    /// What a comparison's value is to the engine, or why the column's cells are never like it.
    fn against<'v>(&self, column: &TableColumn, test: &'v Test, sheet: &Sheet<'_>) -> Result<Against<'v>, String> {
        let (kind, written) = (&column.kind, test.value.as_str());
        let named = |among: &Numbered<'_>, as_kind| match among.numbers.get(written) {
            Some(&number) => Ok(Against::Number(as_kind, f64::from(number))),
            // One that is in no cell, if there is such a one.
            None => self.unfit_value(&OwnValue::Text(written.to_string()), kind).map_or(Ok(Against::Number(as_kind, among.names.len() as f64)), Err),
        };
        match (test.comparison, kind) {
            (Comparison::IsEmpty, _) => Ok(Against::Nothing),
            // The engine says which columns hold a text.
            (Comparison::Contains, _) => Ok(Against::Text(written)),
            (_, Type::Object(_)) => named(&sheet.objects, ValueKind::Object),
            (_, Type::Class(_)) => named(&sheet.classes, ValueKind::Class),
            (_, Type::Enum(_)) => self.own_value_problem(&OwnValue::Text(written.to_string()), kind).map_or(Ok(Against::Text(written)), Err),
            _ => match value_kind(kind) {
                None => Ok(Against::Text(written)),
                Some(as_kind) => {
                    let value = from_text(written, kind, false).ok().flatten().and_then(|value| number(&value, kind));
                    value.map(|value| Against::Number(as_kind, value)).ok_or_else(|| not_a(kind, &written.into()))
                }
            },
        }
    }
}

/// A value of a type that is a number to a run, as that number.
fn number(value: &OwnValue, kind: &Type) -> Option<f64> {
    let coerced;
    let value = if value.fits(kind) {
        value
    } else {
        coerced = crate::coerce(value, kind)?;
        &coerced
    };
    match value {
        // -0 is 0.
        OwnValue::Number(value) | OwnValue::Share(value) => Some(value + 0.0),
        OwnValue::Bool(value) => Some(f64::from(u8::from(*value))),
        OwnValue::Time(time) => Some(time.as_millis() as f64),
        OwnValue::Text(_) | OwnValue::List(_) => None,
    }
}

/// The column that `by` sorts by, and whether the other way round.
fn sorts_by(table: &OpenTable, by: &str) -> Result<(usize, bool), String> {
    let headed = |heading: &str| table.columns.columns.iter().position(|column| column.heading.text() == heading);
    let by = by.trim();
    // A heading may end with such a word itself.
    if let Some(column) = headed(by).filter(|_| !table.is_list()) {
        return Ok((column, false));
    }
    let (column, way) = by.rsplit_once(char::is_whitespace).unwrap_or(if table.is_list() { ("", by) } else { (by, "") });
    let descending = way.eq_ignore_ascii_case("descending");
    let column = if descending || way.eq_ignore_ascii_case("ascending") { column.trim_end() } else { by };
    if table.is_list() {
        return if column.is_empty() { Ok((0, descending)) } else { Err(format!("a list's values are sorted by `ascending` or `descending`, not `{by}`")) };
    }
    Ok((table.column(column)?, descending))
}
