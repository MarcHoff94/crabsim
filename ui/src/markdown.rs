//! The agent's Markdown as the chat draws it, with no egui types: its tables taken out of the text,
//! so the chat draws them with cells that wrap, and a cell's text in spans of plain, bold and code.
//! `egui_commonmark` draws a table as an egui grid whose cells never wrap, so a table is as wide
//! as its widest cells and runs past a narrow chat, and its columns, placed from the last frame's
//! widths, overlap while the agent's text streams in.

/// A piece of the agent's Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// Anything but a table, for `egui_commonmark`.
    Text(String),
    /// A table, every row as many cells as its header.
    Table { header: Vec<String>, rows: Vec<Vec<String>> },
}

/// `text` as its blocks, in order: tables (GitHub's, a header row then a row of dashes) on their
/// own, outside fenced code.
pub fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut blocks = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            plain.push(line);
            at += 1;
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
            plain.push(line);
            at += 1;
            continue;
        }
        let header = cells(line);
        let delimiter = lines.get(at + 1).map(|next| cells(next));
        if line.contains('|') && delimiter.as_ref().is_some_and(|delimiter| is_delimiter(delimiter) && delimiter.len() == header.len()) {
            if !plain.is_empty() {
                blocks.push(Block::Text(plain.join("\n")));
                plain.clear();
            }
            let mut rows = Vec::new();
            at += 2;
            while at < lines.len() && lines[at].contains('|') && !lines[at].trim().is_empty() {
                let mut row = cells(lines[at]);
                row.resize(header.len(), String::new());
                rows.push(row);
                at += 1;
            }
            blocks.push(Block::Table { header, rows });
            continue;
        }
        plain.push(line);
        at += 1;
    }
    if !plain.is_empty() {
        blocks.push(Block::Text(plain.join("\n")));
    }
    blocks
}

/// A row's cells: split at the pipes outside code and not escaped, the outer pipes left out.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').filter(|_| !line.ends_with("\\|")).unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut code = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cell.push('|');
                chars.next();
            }
            '`' => {
                code = !code;
                cell.push(c);
            }
            '|' if !code => cells.push(std::mem::take(&mut cell).trim().to_string()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_string());
    cells
}

/// A table's second row: every cell dashes, with a colon at either end for its alignment.
fn is_delimiter(cells: &[String]) -> bool {
    !cells.is_empty() && cells.iter().all(|cell| {
        let dashes = cell.trim_start_matches(':').trim_end_matches(':');
        !dashes.is_empty() && dashes.chars().all(|c| c == '-')
    })
}

/// A piece of a cell's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub code: bool,
}

/// A cell's text in spans: `code` between backticks, **bold** between double stars, the rest
/// plain, the markers left out.
pub fn spans(text: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut push = |text: &str, bold: bool, code: bool| {
        if !text.is_empty() {
            spans.push(Span { text: text.to_string(), bold, code });
        }
    };
    let mut bold = false;
    let mut rest = text;
    while !rest.is_empty() {
        let code_at = rest.find('`');
        let bold_at = rest.find("**");
        match (code_at, bold_at) {
            (Some(code), bold_marker) if bold_marker.is_none_or(|marker| code < marker) => {
                push(&rest[..code], bold, false);
                match rest[code + 1..].find('`') {
                    Some(end) => {
                        push(&rest[code + 1..code + 1 + end], bold, true);
                        rest = &rest[code + 1 + end + 1..];
                    }
                    None => {
                        push(&rest[code..], bold, false);
                        rest = "";
                    }
                }
            }
            (_, Some(marker)) => {
                push(&rest[..marker], bold, false);
                bold = !bold;
                rest = &rest[marker + 2..];
            }
            _ => {
                push(rest, bold, false);
                rest = "";
            }
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(header: &[&str], rows: &[&[&str]]) -> Block {
        Block::Table {
            header: header.iter().map(|cell| cell.to_string()).collect(),
            rows: rows.iter().map(|row| row.iter().map(|cell| cell.to_string()).collect()).collect(),
        }
    }

    #[test]
    fn a_table_is_taken_out_of_the_text_around_it() {
        let text = "Before I change it:\n\n| What I need | What I'd assume |\n|---|:---:|\n| Conveyor speed | 0.5 m/s |\n| Size | `0.6 m × 0.4 m` |\n\nThen I'll build it.";
        assert_eq!(
            blocks(text),
            [
                Block::Text("Before I change it:\n".into()),
                table(&["What I need", "What I'd assume"], &[&["Conveyor speed", "0.5 m/s"], &["Size", "`0.6 m × 0.4 m`"]]),
                Block::Text("\nThen I'll build it.".into()),
            ]
        );
    }

    #[test]
    fn a_row_has_as_many_cells_as_its_header_and_pipes_in_code_or_escaped_stay() {
        let text = "a | b\n--|--\n`x | y` | z \\| w\nonly one |";
        assert_eq!(blocks(text), [table(&["a", "b"], &[&["`x | y`", "z | w"], &["only one", ""]])]);
    }

    #[test]
    fn fenced_code_and_text_with_pipes_stay_text() {
        let text = "```\n| a | b |\n|---|---|\n```\nA | not a table";
        assert_eq!(blocks(text), [Block::Text(text.into())]);
    }

    #[test]
    fn a_cell_is_plain_bold_and_code() {
        let span = |text: &str, bold, code| Span { text: text.into(), bold, code };
        assert_eq!(spans("**Sources:** two, `Source StatorA` and more"), [span("Sources:", true, false), span(" two, ", false, false), span("Source StatorA", false, true), span(" and more", false, false)]);
        assert_eq!(spans("an `unclosed tick"), [span("an ", false, false), span("`unclosed tick", false, false)]);
    }
}
