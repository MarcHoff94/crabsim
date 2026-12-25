//! Reading and writing a table's rows as a CSV file (ADR 0044), as Excel and most programs do: cells
//! parted by commas, semicolons or tabs, whichever the first line has most of, a cell holding one of
//! those, a line break or a quote standing in quotes, a quote in it doubled.

/// A CSV file's lines that hold anything, each with its line in the file, counted from 1.
pub(crate) struct Csv {
    pub rows: Vec<(usize, Vec<String>)>,
    /// Whether a decimal comma is one: where semicolons part the cells, as a German Excel writes.
    pub decimal_comma: bool,
}

/// Reads a CSV file's bytes, or says why they aren't one.
pub(crate) fn read(bytes: &[u8]) -> Result<Csv, String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Err("isn't UTF-8 text: save it as \"CSV UTF-8\"".into());
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let separator = separator(text);
    let mut rows = Vec::new();
    let (mut row, mut cell) = (Vec::new(), String::new());
    // The line now and the one its row began on.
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
    rows.retain(|(_, row)| row.iter().any(|cell| !cell.trim().is_empty()));
    Ok(Csv { rows, decimal_comma: separator == ';' })
}

/// Writes lines of cells as a CSV file with a byte order mark, a cell in quotes where it holds what
/// would part cells or lines.
pub(crate) fn write(lines: &[Vec<String>], separator: char) -> String {
    let mut text = String::from('\u{feff}');
    for line in lines {
        for (at, cell) in line.iter().enumerate() {
            if at > 0 {
                text.push(separator);
            }
            // Any of the three in a cell would count for the first line's separator.
            if cell.contains([',', ';', '\t', '"', '\n', '\r']) {
                text.push('"');
                text.push_str(&cell.replace('"', "\"\""));
                text.push('"');
            } else {
                text.push_str(cell);
            }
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

    fn rows(text: &str) -> Vec<(usize, Vec<String>)> {
        read(text.as_bytes()).unwrap().rows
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
        assert!(read(b"Part;Weight\nFrame;1,5").unwrap().decimal_comma);
        assert_eq!(rows("30s\n45s"), [row(1, &["30s"]), row(2, &["45s"])], "one column has no separator");
    }

    #[test]
    fn quotes_hold_what_would_part_cells_or_lines() {
        assert_eq!(rows("a,b\n\"1,\"\"x\"\"\",\"two\nlines\"\nc,d\n"), [row(1, &["a", "b"]), row(2, &["1,\"x\"", "two\nlines"]), row(4, &["c", "d"])]);
        assert!(read(b"a,\"b\nc").err().unwrap().contains("line 1"));
    }

    #[test]
    fn a_byte_order_mark_and_empty_lines_are_passed_over() {
        assert_eq!(rows("\u{feff}a,b\n\n,\n1,\n"), [row(1, &["a", "b"]), row(4, &["1", ""])]);
        assert!(read(&[b'M', 0xfc, b'l']).err().unwrap().contains("CSV UTF-8"));
    }
}
