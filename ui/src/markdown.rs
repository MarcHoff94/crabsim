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

/// Where a link to an object on the canvas points: crabsim's own, never opened in a browser.
const OBJECT_LINK: &str = "crabsim:object/";

/// The link to the object named `name` on the canvas.
pub fn object_link(name: &str) -> String {
    let mut link = OBJECT_LINK.to_string();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            link.push(byte as char);
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    link
}

/// The object a link points at, if it is a link to one.
pub fn object_of_link(link: &str) -> Option<String> {
    let encoded = link.strip_prefix(OBJECT_LINK)?.as_bytes();
    let mut bytes = Vec::new();
    let mut at = 0;
    while at < encoded.len() {
        if encoded[at] == b'%' && at + 2 < encoded.len() {
            bytes.push(u8::from_str_radix(std::str::from_utf8(&encoded[at + 1..at + 3]).ok()?, 16).ok()?);
            at += 3;
        } else {
            bytes.push(encoded[at]);
            at += 1;
        }
    }
    String::from_utf8(bytes).ok()
}

/// Where a link to a run in the Runs tab points: crabsim's own, as an object's.
const RUN_LINK: &str = "crabsim:run/";

/// The run id at the start of `text`, such as `run-12`, if one is there whole.
fn run_id_at(text: &str) -> Option<&str> {
    let digits = text.strip_prefix("run-")?;
    let count = digits.bytes().take_while(u8::is_ascii_digit).count();
    let next = digits[count..].chars().next();
    (count > 0 && !next.is_some_and(|c| c.is_alphanumeric() || c == '_')).then(|| &text[..4 + count])
}

/// The link to the run `id` in the Runs tab.
pub fn run_link(id: &str) -> String {
    format!("{RUN_LINK}{id}")
}

/// The runs `link_objects` linked in its text, each once, in the order found.
pub fn linked_runs(linked: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (at, _) in linked.match_indices(&format!("]({RUN_LINK}")) {
        let rest = &linked[at + 2 + RUN_LINK.len()..];
        if let Some(id) = run_id_at(rest)
            && !found.iter().any(|known| known == id)
        {
            found.push(id.to_string());
        }
    }
    found
}

/// The agent's Markdown with every object named in `names` a link to it on the canvas (spec
/// issue 174, PR 2), and every run id such as `run-12` a link to it in the Runs tab, the longest name first, and the names linked, each once, in the order found.
/// Only a whole name is one, not part of a longer word; a code span is one only if it holds a
/// name and nothing else; fenced code and the agent's own links stay as they are.
pub fn link_objects(text: &str, names: &[String]) -> (String, Vec<String>) {
    let mut sorted: Vec<&str> = names.iter().map(String::as_str).filter(|name| !name.is_empty()).collect();
    sorted.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let mut found: Vec<String> = Vec::new();
    let mut note = |name: &str| {
        if !found.iter().any(|known| known == name) {
            found.push(name.to_string());
        }
    };
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    for (number, line) in text.split('\n').enumerate() {
        if number > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
            out.push_str(line);
            continue;
        }
        link_line(line, &sorted, &mut out, &mut note);
    }
    (out, found)
}

/// One line outside fenced code, with its objects linked.
fn link_line(line: &str, names: &[&str], out: &mut String, note: &mut impl FnMut(&str)) {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut at = 0;
    while at < line.len() {
        let rest = &line[at..];
        // A code span: a link if it holds a name and nothing else.
        if rest.starts_with('`') {
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let fence = &rest[..ticks];
            if let Some(close) = rest[ticks..].find(fence) {
                let inner = &rest[ticks..ticks + close];
                match names.iter().find(|name| **name == inner.trim()) {
                    Some(name) => {
                        out.push_str(&format!("[{name}]({})", object_link(name)));
                        note(name);
                    }
                    None => match run_id_at(inner.trim()).filter(|id| *id == inner.trim()) {
                        Some(id) => out.push_str(&format!("[{id}]({})", run_link(id))),
                        None => out.push_str(&rest[..ticks + close + ticks]),
                    },
                }
                at += ticks + close + ticks;
                continue;
            }
        }
        // The agent's own link, kept whole.
        if rest.starts_with('[')
            && let Some(middle) = rest.find("](")
                && let Some(end) = rest[middle..].find(')') {
                    out.push_str(&rest[..middle + end + 1]);
                    at += middle + end + 1;
                    continue;
                }
        let before = line[..at].chars().next_back();
        if !word(before)
            && let Some(name) = names.iter().find(|name| rest.starts_with(**name) && !word(rest[name.len()..].chars().next())) {
                out.push_str(&format!("[{name}]({})", object_link(name)));
                note(name);
                at += name.len();
                continue;
            }
        if !word(before)
            && let Some(id) = run_id_at(rest)
        {
            out.push_str(&format!("[{id}]({})", run_link(id)));
            at += id.len();
            continue;
        }
        let c = rest.chars().next().expect("not at the end");
        out.push(c);
        at += c.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ids_become_links_to_the_runs_tab() {
        let names = vec!["Mill".to_string()];
        let (linked, found) = link_objects("run-12 beat `run-3` at Mill; a rerun-4 and run-x aren't runs, nor [run-5](http://x).", &names);
        assert_eq!(
            linked,
            "[run-12](crabsim:run/run-12) beat [run-3](crabsim:run/run-3) at [Mill](crabsim:object/Mill); a rerun-4 and run-x aren't runs, nor [run-5](http://x)."
        );
        assert_eq!(found, ["Mill"], "only objects are named as found");
        assert_eq!(linked_runs(&linked), ["run-12", "run-3"]);
        assert_eq!(link_objects("```\nrun-1\n```", &names).0, "```\nrun-1\n```", "fenced code stays as it is");
    }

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

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn object_names_become_links_to_the_canvas_the_longest_first() {
        let (linked, found) = link_objects("Press A is busy, so Press waits; Pressure is no object.", &names(&["Press", "Press A"]));
        assert_eq!(linked, format!("[Press A]({}) is busy, so [Press]({}) waits; Pressure is no object.", object_link("Press A"), object_link("Press")));
        assert_eq!(found, names(&["Press A", "Press"]));
        assert_eq!(object_of_link(&object_link("Station 1 (B)")).as_deref(), Some("Station 1 (B)"));
        assert_eq!(object_of_link("https://example.com"), None);
    }

    #[test]
    fn a_name_in_code_is_a_link_only_as_the_whole_code_span() {
        let (linked, _) = link_objects("Set `Press A` and `Press A.process_time`.", &names(&["Press A"]));
        assert_eq!(linked, format!("Set [Press A]({}) and `Press A.process_time`.", object_link("Press A")));
        let fenced = "```\nPress A\n```";
        assert_eq!(link_objects(fenced, &names(&["Press A"])).0, fenced, "fenced code stays as it is");
        let link = "[Press A](https://example.com) and Press A";
        assert_eq!(link_objects(link, &names(&["Press A"])).0, format!("[Press A](https://example.com) and [Press A]({})", object_link("Press A")), "a link stays");
        assert_eq!(link_objects("Station 10 and Station 1", &names(&["Station 1"])).0, format!("Station 10 and [Station 1]({})", object_link("Station 1")), "not inside a longer name");
    }
}
