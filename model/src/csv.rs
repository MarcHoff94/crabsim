//! Reading and writing a table's rows as a CSV file (ADR 0044), as Excel and most programs do: cells
//! parted by commas, semicolons or tabs, whichever the first line has most of, a cell holding one of
//! those, a line break or a quote standing in quotes, a quote in it doubled.

use std::borrow::Cow;

/// A CSV file's lines that hold anything, read one after another, each cell a piece of the file but
/// for the few in quotes.
pub(crate) struct Lines<'t> {
    text: &'t str,
    at: usize,
    /// The line in the file, counted from 1.
    line: usize,
    separator: char,
}

impl<'t> Lines<'t> {
    /// The lines of a file's bytes, or why they are no text.
    pub fn new(bytes: &'t [u8]) -> Result<Lines<'t>, String> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Err("isn't UTF-8 text: save it as \"CSV UTF-8\"".into());
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        Ok(Lines { text, at: 0, line: 1, separator: separator(text) })
    }

    /// Whether a decimal comma is one: where semicolons part the cells, as a German Excel writes.
    pub fn decimal_comma(&self) -> bool {
        self.separator == ';'
    }

    /// Puts the cells of the next line that holds any into `cells`, and gives the line they begin on,
    /// `None` after the last.
    pub fn next(&mut self, cells: &mut Vec<Cow<'t, str>>) -> Result<Option<usize>, String> {
        while self.at < self.text.len() {
            let first = self.line;
            cells.clear();
            while self.cell(cells)? {}
            if cells.iter().any(|cell| !cell.trim().is_empty()) {
                return Ok(Some(first));
            }
        }
        cells.clear();
        Ok(None)
    }

    /// Reads one cell and what ends it, and says whether another follows on its line.
    fn cell(&mut self, cells: &mut Vec<Cow<'t, str>>) -> Result<bool, String> {
        let (text, bytes, from) = (self.text, self.text.as_bytes(), self.at);
        let separator = self.separator as u8;
        // What was read before a quote, and between two.
        let (mut quoted, mut from) = (None::<String>, from);
        loop {
            // None of these is ever a part of another character in UTF-8.
            let end = bytes[self.at..].iter().position(|&byte| byte == separator || matches!(byte, b'\n' | b'\r' | b'"')).map_or(bytes.len(), |more| self.at + more);
            self.at = end;
            if bytes.get(end) == Some(&b'"') {
                let so_far = quoted.as_deref().unwrap_or_default();
                if so_far.trim().is_empty() && text[from..end].trim().is_empty() {
                    quoted = Some(self.in_quotes()?);
                    from = self.at;
                } else {
                    // One in the middle of a cell is only a character.
                    self.at += 1;
                }
                continue;
            }
            let rest = &text[from..end];
            cells.push(match quoted {
                Some(quoted) if rest.is_empty() => Cow::Owned(quoted),
                Some(quoted) => Cow::Owned(quoted + rest),
                None => Cow::Borrowed(rest),
            });
            let Some(&ended_by) = bytes.get(end) else { return Ok(false) };
            self.at += 1;
            if ended_by == separator {
                // A separator at the very end has an empty cell after it.
                if self.at == bytes.len() {
                    cells.push(Cow::Borrowed(""));
                }
                return Ok(self.at < bytes.len());
            }
            self.at += usize::from(ended_by == b'\r' && bytes.get(self.at) == Some(&b'\n'));
            self.line += 1;
            return Ok(false);
        }
    }

    /// What stands between the quote here and the one that closes it, a doubled one being one.
    fn in_quotes(&mut self) -> Result<String, String> {
        let (opened, mut cell) = (self.line, String::new());
        self.at += 1;
        loop {
            let rest = &self.text[self.at..];
            let Some(end) = rest.find('"') else { return Err(format!("has a quote on line {opened} that no other closes")) };
            cell.push_str(&rest[..end]);
            self.line += rest[..end].bytes().filter(|&byte| byte == b'\n').count();
            self.at += end + 1;
            if !rest[end + 1..].starts_with('"') {
                return Ok(cell);
            }
            cell.push('"');
            self.at += 1;
        }
    }
}

/// Puts a cell at the end of a file's text, in quotes where it holds what would part cells or lines.
pub(crate) fn push_cell(text: &mut String, cell: &str) {
    // Any of the three in a cell would count for the first line's separator.
    if !cell.bytes().any(|byte| matches!(byte, b',' | b';' | b'\t' | b'"' | b'\n' | b'\r')) {
        return text.push_str(cell);
    }
    text.push('"');
    for (at, part) in cell.split('"').enumerate() {
        if at > 0 {
            text.push_str("\"\"");
        }
        text.push_str(part);
    }
    text.push('"');
}

/// Writes lines of cells as a CSV file with a byte order mark.
pub(crate) fn write(lines: &[Vec<String>], separator: char) -> String {
    let mut text = String::from('\u{feff}');
    for line in lines {
        for (at, cell) in line.iter().enumerate() {
            if at > 0 {
                text.push(separator);
            }
            push_cell(&mut text, cell);
        }
        text.push_str("\r\n");
    }
    text
}

/// What parts the cells: whichever of the three the first line has most of outside quotes.
pub fn separator(text: &str) -> char {
    let mut quoted = false;
    let mut counts = [(',', 0), (';', 0), ('\t', 0)];
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' | '\r' if !quoted => break,
            c if !quoted => counts.iter_mut().filter(|(known, _)| *known == c).for_each(|(_, count)| *count += 1),
            _ => {}
        }
    }
    // The first of several alike.
    counts.into_iter().rev().max_by_key(|(_, count)| *count).map_or(',', |(separator, _)| separator)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Vec<(usize, Vec<String>)>, String> {
        let (mut lines, mut cells, mut rows) = (Lines::new(text.as_bytes())?, Vec::new(), Vec::new());
        while let Some(line) = lines.next(&mut cells)? {
            rows.push((line, cells.iter().map(|cell| cell.to_string()).collect()));
        }
        Ok(rows)
    }

    fn rows(text: &str) -> Vec<(usize, Vec<String>)> {
        read(text).unwrap()
    }

    /// The same said as plainly as can be, one character after another.
    fn plainly(text: &str) -> Result<Vec<(usize, Vec<String>)>, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let separator = separator(text);
        let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
        let (mut line, mut first) = (1, 1);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' if cell.trim().is_empty() => {
                    cell.clear();
                    let opened = line;
                    loop {
                        match chars.next() {
                            None => return Err(format!("has a quote on line {opened} that no other closes")),
                            Some('"') if chars.peek() == Some(&'"') => {
                                chars.next();
                                cell.push('"');
                            }
                            Some('"') => break,
                            Some(c) => {
                                line += usize::from(c == '\n');
                                cell.push(c);
                            }
                        }
                    }
                }
                '\r' if chars.peek() == Some(&'\n') => {}
                '\n' | '\r' => {
                    line += 1;
                    row.push(std::mem::take(&mut cell));
                    rows.push((std::mem::replace(&mut first, line), std::mem::take(&mut row)));
                }
                c if c == separator => row.push(std::mem::take(&mut cell)),
                c => cell.push(c),
            }
        }
        if !cell.is_empty() || !row.is_empty() {
            row.push(cell);
            rows.push((first, row));
        }
        rows.retain(|(_, row): &(usize, Vec<String>)| row.iter().any(|cell| !cell.trim().is_empty()));
        Ok(rows)
    }

    #[test]
    fn any_text_is_read_as_one_character_after_another_is() {
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut random = StdRng::seed_from_u64(447);
        let pieces = ["a", "ü", " ", ",", ",", ";", "\t", "\"", "\"", "\"\"", "\n", "\r\n", "\r", "47.5", "\u{feff}"];
        for _ in 0..100_000 {
            let text: String = (0..random.random_range(0..14)).map(|_| pieces[random.random_range(0..pieces.len())]).collect();
            assert_eq!(read(&text), plainly(&text), "{text:?}");
        }
    }

    fn row(line: usize, cells: &[&str]) -> (usize, Vec<String>) {
        (line, cells.iter().map(|cell| cell.to_string()).collect())
    }

    #[test]
    fn commas_semicolons_and_tabs_part_the_cells() {
        for separator in [",", ";", "\t"] {
            let text = format!("Part{separator}Time\r\nFrame{separator}45s\r\n");
            assert_eq!(rows(&text), [row(1, &["Part", "Time"]), row(2, &["Frame", "45s"])], "{separator:?}");
        }
        assert!(Lines::new(b"Part;Weight\nFrame;1,5").unwrap().decimal_comma());
        assert_eq!(rows("30s\n45s"), [row(1, &["30s"]), row(2, &["45s"])], "one column has no separator");
    }

    #[test]
    fn quotes_hold_what_would_part_cells_or_lines() {
        assert_eq!(rows("a,b\n\"1,\"\"x\"\"\",\"two\nlines\"\nc,d\n"), [row(1, &["a", "b"]), row(2, &["1,\"x\"", "two\nlines"]), row(4, &["c", "d"])]);
        assert!(read("a,\"b\nc").err().unwrap().contains("line 1"));
    }

    #[test]
    fn a_byte_order_mark_and_empty_lines_are_passed_over() {
        assert_eq!(rows("\u{feff}a,b\n\n,\n1,\n"), [row(1, &["a", "b"]), row(4, &["1", ""])]);
        assert!(Lines::new(&[b'M', 0xfc, b'l']).err().unwrap().contains("CSV UTF-8"));
    }
}
