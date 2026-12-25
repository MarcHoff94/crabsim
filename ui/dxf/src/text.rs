//! Texts as filled letters, in the window's own font: a DXF names fonts of the CAD program, which
//! aren't there. Their size, place, turn, alignment and line breaks are the drawing's.

use crate::colours::{of_index, of_number, on_dark};
use crate::shapes::{Colour, Placing, Point, Shapes, Style};
use crate::tags::Record;
use lyon_tessellation::math::point;
use lyon_tessellation::path::path::Builder;
use lyon_tessellation::{BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers};
use std::collections::HashMap;

/// How far a letter's outline may leave its curves, in heights of a capital: a letter at 40 pixels
/// is right to half a pixel.
const TOLERANCE: f32 = 0.012;

/// From one line's foot to the next's, in heights of a capital.
const LINE_APART: f64 = 5.0 / 3.0;

/// The most characters of one text that are drawn.
const MOST_CHARACTERS: usize = 20_000;

/// A letter in heights of a capital, its foot at 0.
#[derive(Default)]
struct Letter {
    points: Vec<Point>,
    indices: Vec<u32>,
    /// How far on the next one stands.
    advance: f64,
}

/// The font's letters, each worked out when it is first used.
pub(crate) struct Letters {
    face: ttf_parser::Face<'static>,
    capital: f64,
    known: HashMap<char, Letter>,
}

struct Outline(Builder, bool);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.begin(point(x, y));
        self.1 = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(point(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quadratic_bezier_to(point(x1, y1), point(x, y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_bezier_to(point(x1, y1), point(x2, y2), point(x, y));
    }
    fn close(&mut self) {
        if std::mem::take(&mut self.1) {
            self.0.end(true);
        }
    }
}

impl Letters {
    pub(crate) fn new() -> Letters {
        let face = ttf_parser::Face::parse(include_bytes!("../../fonts/Inter-Regular.ttf"), 0).expect("the window's own font can be read");
        let capital = f64::from(face.capital_height().unwrap_or(face.units_per_em() as i16 * 7 / 10));
        Letters { face, capital, known: HashMap::new() }
    }

    fn letter(&mut self, character: char) -> &Letter {
        let (face, capital) = (&self.face, self.capital);
        self.known.entry(character).or_insert_with(|| {
            let character = if character == '\t' { ' ' } else { character };
            let glyph = face.glyph_index(character).unwrap_or_default();
            let advance = f64::from(face.glyph_hor_advance(glyph).unwrap_or_default()) / capital;
            let mut outline = Outline(Builder::new(), false);
            let drawn = face.outline_glyph(glyph, &mut outline).is_some();
            let mut buffers: VertexBuffers<Point, u32> = VertexBuffers::new();
            if drawn {
                // A letter that can't be filled is left out, its room kept.
                let _ = FillTessellator::new().tessellate_path(
                    &outline.0.build(),
                    &FillOptions::non_zero().with_tolerance(TOLERANCE * capital as f32),
                    &mut BuffersBuilder::new(&mut buffers, |vertex: FillVertex| vertex.position().to_array().map(|at| f64::from(at) / capital)),
                );
            }
            Letter { points: buffers.vertices, indices: buffers.indices, advance }
        })
    }

    fn width(&mut self, text: &str) -> f64 {
        text.chars().map(|character| self.letter(character).advance).sum()
    }

    /// Adds `text` as one fill, its foot along the x axis of `placing`.
    fn write(&mut self, text: &str, style: Style, placing: Placing, into: &mut Shapes) {
        let (mut points, mut indices, mut x) = (Vec::new(), Vec::new(), 0.0);
        for character in text.chars() {
            let letter = self.letter(character);
            let first = points.len() as u32;
            points.extend(letter.points.iter().map(|[px, py]| placing.of([px + x, *py])));
            indices.extend(letter.indices.iter().map(|index| first + index));
            x += letter.advance;
        }
        if !indices.is_empty() {
            into.fill(style, points, indices);
        }
    }
}

/// `text` without the codes a one-line text can hold: `%%d` for a degree sign, `\U+2205` for a
/// character by its number, and those switching a line under or over it.
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        if let Some(code) = rest.strip_prefix("%%") {
            let number: String = code.chars().take(3).take_while(char::is_ascii_digit).collect();
            if number.len() == 3 {
                out.extend(number.parse().ok().and_then(char::from_u32));
                rest = &code[3..];
                continue;
            }
            let sign = code.chars().next();
            match sign.map(|sign| sign.to_ascii_lowercase()) {
                Some('d') => out.push('°'),
                Some('c') => out.push('Ø'),
                Some('p') => out.push('±'),
                Some('%') => out.push('%'),
                Some('u' | 'o' | 'k') => {}
                _ => {
                    out.push_str("%%");
                    rest = code;
                    continue;
                }
            }
            rest = &code[sign.map_or(0, char::len_utf8)..];
        } else if let Some((unicode, after)) = by_number(rest) {
            out.push(unicode);
            rest = after;
        } else {
            out.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    out
}

/// The character `\U+2205` at the start of `text` stands for, and what follows it.
fn by_number(text: &str) -> Option<(char, &str)> {
    let digits = text.strip_prefix("\\U+").or_else(|| text.strip_prefix("\\u+"))?.get(..4)?;
    Some((char::from_u32(u32::from_str_radix(digits, 16).ok()?)?, &text[7..]))
}

/// How a text style draws the texts in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextStyle {
    pub(crate) width: f64,
}

impl Default for TextStyle {
    fn default() -> TextStyle {
        TextStyle { width: 1.0 }
    }
}

/// Draws a `TEXT`, or the value of a block's attribute, which is written like one.
pub(crate) fn line(record: &Record, text_style: TextStyle, style: Style, placing: Placing, letters: &mut Letters, into: &mut Shapes) {
    let text: String = plain(&record.text(1).unwrap_or_default()).chars().filter(|character| !character.is_control()).take(MOST_CHARACTERS).collect();
    let (Some(first), height) = (record.point(10), record.number(40).unwrap_or(1.0)) else { return };
    let mut turn = record.number(50).unwrap_or_default().to_radians();
    let mut stretch = record.number(41).filter(|width| *width > 0.0).unwrap_or(text_style.width);
    let lean = record.number(51).unwrap_or_default().to_radians().tan();
    let mirrored = record.integer(71).unwrap_or_default();
    // An attribute gives where it stands vertically with another code than a text does.
    let vertical = record.integer(if record.kind == "TEXT" { 73 } else { 74 }).unwrap_or_default();
    let horizontal = record.integer(72).unwrap_or_default();
    let second = record.point(11).unwrap_or(first);
    let width = letters.width(&text);
    let mut size = height;
    let mut at = if horizontal != 0 || vertical != 0 { second } else { first };
    if matches!(horizontal, 3 | 5) {
        // Between two points: as high as it comes to, or as high as it says and narrower.
        let (dx, dy) = (second[0] - first[0], second[1] - first[1]);
        let room = dx.hypot(dy);
        if room > 0.0 && width > 0.0 {
            turn = dy.atan2(dx);
            if horizontal == 3 {
                size = room / width / stretch;
            } else {
                stretch = room / width / height;
            }
        }
        at = first;
    }
    let left = match horizontal {
        1 | 4 => -width / 2.0,
        2 => -width,
        _ => 0.0,
    };
    let foot = match (horizontal, vertical) {
        (4, _) | (_, 2) => -0.5,
        (_, 1) => 0.3,
        (_, 3) => -1.0,
        _ => 0.0,
    };
    let sign = |bit: i64| if mirrored & bit != 0 { -1.0 } else { 1.0 };
    let own = Placing::at(at, turn, [size * stretch * sign(2), size * sign(4)]);
    let leaning = Placing { c: lean, ..Placing::AS_IT_IS };
    let to_the_foot = Placing { e: left, f: foot, ..Placing::AS_IT_IS };
    letters.write(&text, style, placing.after(own).after(leaning).after(to_the_foot), into);
}

/// How a piece of a text of several lines is written.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    /// In heights of the text.
    height: f64,
    width: f64,
    colour: Option<Colour>,
}

#[derive(Debug, PartialEq)]
enum Piece {
    Word(String, Look),
    Space(Look),
    NewLine,
}

/// Takes a text of several lines apart: its words, spaces and line breaks, each word with its
/// look, and the codes for fonts, lines under and stacked fractions left out.
fn pieces(text: &str, height: f64) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut look = Look { height: 1.0, width: 1.0, colour: None };
    let mut outer = Vec::new();
    let mut word = String::new();
    let mut rest = text;
    fn end(word: &mut String, look: Look, pieces: &mut Vec<Piece>) {
        if !word.is_empty() {
            pieces.push(Piece::Word(std::mem::take(word), look));
        }
    }
    while let Some(character) = rest.chars().next() {
        if let Some((unicode, after)) = by_number(rest) {
            word.push(unicode);
            rest = after;
            continue;
        }
        let after = &rest[character.len_utf8()..];
        rest = after;
        match character {
            '{' => outer.push(look),
            '}' => {
                end(&mut word, look, &mut pieces);
                look = outer.pop().unwrap_or(look);
            }
            '\\' => {
                let Some(code) = after.chars().next() else { break };
                rest = &after[code.len_utf8()..];
                let mut value = || {
                    let (value, after) = rest.split_once(';').unwrap_or((rest, ""));
                    rest = after;
                    value
                };
                match code {
                    'P' | 'N' | 'X' => {
                        end(&mut word, look, &mut pieces);
                        pieces.push(Piece::NewLine);
                    }
                    '~' => word.push('\u{a0}'),
                    'f' | 'F' | 'p' | 'Q' | 'T' | 'A' => {
                        value();
                    }
                    'H' => {
                        end(&mut word, look, &mut pieces);
                        let value = value();
                        // `1.5x` is as many times as high, a plain number a height of its own.
                        let new = match value.trim_end_matches(['x', 'X']) {
                            times if times != value => times.parse().map(|times: f64| look.height * times),
                            own => own.parse().map(|own: f64| own / height),
                        };
                        look.height = new.ok().filter(|height| *height > 0.0 && height.is_finite()).unwrap_or(look.height);
                    }
                    'W' => {
                        end(&mut word, look, &mut pieces);
                        look.width = value().trim_end_matches(['x', 'X']).parse().ok().filter(|width| *width > 0.0).unwrap_or(look.width);
                    }
                    'C' | 'c' => {
                        end(&mut word, look, &mut pieces);
                        let number = value().parse::<i64>();
                        look.colour = match (code, number) {
                            ('C', Ok(0)) => Some(Colour::ByBlock),
                            ('C', Ok(index @ 1..=255)) => Some(Colour::Own(on_dark(of_index(index)))),
                            // Written the other way round than anywhere else, blue first.
                            ('c', Ok(number)) => {
                                let [blue, green, red] = of_number(number);
                                Some(Colour::Own(on_dark([red, green, blue])))
                            }
                            _ => None,
                        };
                    }
                    'S' => word.extend(value().chars().filter(|&character| character != ' ').map(|character| if matches!(character, '^' | '#') { '/' } else { character })),
                    'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {}
                    literal => word.push(literal),
                }
            }
            '^' => match after.chars().next() {
                Some('J') => {
                    end(&mut word, look, &mut pieces);
                    pieces.push(Piece::NewLine);
                    rest = &after[1..];
                }
                Some('I' | ' ' | 'M') => {
                    end(&mut word, look, &mut pieces);
                    pieces.push(Piece::Space(look));
                    rest = &after[1..];
                }
                _ => word.push('^'),
            },
            '\n' => {
                end(&mut word, look, &mut pieces);
                pieces.push(Piece::NewLine);
            }
            ' ' | '\t' => {
                end(&mut word, look, &mut pieces);
                pieces.push(Piece::Space(look));
            }
            '%' if after.starts_with('%') => {
                // The same codes as a one-line text's.
                let code = &after[1..];
                let digits = code.bytes().take(3).filter(u8::is_ascii_digit).count();
                let length = match code.chars().next() {
                    _ if digits == 3 => 3,
                    Some(sign) if sign.is_ascii_alphabetic() || sign == '%' => 1,
                    _ => 0,
                };
                word.push_str(&plain(&format!("%%{}", &code[..length])));
                rest = &code[length..];
            }
            character if character.is_control() => {}
            character => word.push(character),
        }
    }
    end(&mut word, look, &mut pieces);
    pieces
}

/// What a text says, without the codes in it and with a space for each line break.
pub(crate) fn says(record: &Record) -> String {
    if record.kind != "MTEXT" {
        return plain(&record.text(1).unwrap_or_default()).trim().to_string();
    }
    let mut says = String::new();
    for piece in pieces(&whole(record), 1.0) {
        match piece {
            Piece::Word(word, _) => says.push_str(&word),
            Piece::Space(_) | Piece::NewLine if !says.ends_with(' ') => says.push(' '),
            Piece::Space(_) | Piece::NewLine => {}
        }
    }
    says.replace('\u{a0}', " ").trim().to_string()
}

/// The text of an `MTEXT`, in pieces of 250 characters, the last with a code of its own.
fn whole(record: &Record) -> String {
    let mut text = String::new();
    for at in 0..record.len() {
        if matches!(record.code(at), 1 | 3) {
            text.push_str(&record.text_at(at));
        }
    }
    if let Some((end, _)) = text.char_indices().nth(MOST_CHARACTERS) {
        text.truncate(end);
    }
    text
}

/// Draws an `MTEXT`: lines broken at its width, in the place of nine its point says.
pub(crate) fn paragraph(record: &Record, text_style: TextStyle, style: Style, placing: Placing, letters: &mut Letters, into: &mut Shapes) {
    let text = whole(record);
    let Some(at) = record.point(10) else { return };
    let height = record.number(40).filter(|height| *height > 0.0).unwrap_or(1.0);
    let turn = match record.point(11) {
        Some([x, y]) if (x, y) != (0.0, 0.0) => y.atan2(x),
        _ => record.number(50).unwrap_or_default().to_radians(),
    };
    let stretch = text_style.width;
    let room = record.number(41).filter(|width| *width > 0.0).map_or(f64::MAX, |width| width / height / stretch);
    // Lines of words, each word with where it begins.
    let mut lines: Vec<(Vec<(String, Look, f64)>, f64)> = vec![(Vec::new(), 0.0)];
    let mut space = 0.0;
    for piece in pieces(&text, height) {
        match piece {
            Piece::NewLine => {
                lines.push((Vec::new(), 0.0));
                space = 0.0;
            }
            Piece::Space(look) => space += letters.width(" ") * look.height * look.width,
            Piece::Word(word, look) => {
                let width = letters.width(&word) * look.height * look.width;
                let (words, x) = lines.last().expect("there is always a line");
                // A little more than its room, since this isn't the font it was broken for.
                if !words.is_empty() && x + space + width > room * 1.1 {
                    lines.push((Vec::new(), 0.0));
                    space = 0.0;
                }
                let (words, x) = lines.last_mut().expect("there is always a line");
                *x += std::mem::take(&mut space);
                words.push((word, look, *x));
                *x += width;
            }
        }
    }
    let apart = LINE_APART * record.number(44).filter(|factor| *factor > 0.0).unwrap_or(1.0);
    let attached = record.integer(71).unwrap_or(1).clamp(1, 9) - 1;
    let tall = 1.0 + apart * (lines.len() - 1) as f64;
    let top = [0.0, tall / 2.0, tall][attached as usize / 3];
    let own = placing.after(Placing::at(at, turn, [height * stretch, height]));
    for (index, (words, width)) in lines.into_iter().enumerate() {
        let left = [0.0, -width / 2.0, -width][attached as usize % 3];
        let foot = top - 1.0 - apart * index as f64;
        for (word, look, x) in words {
            let style = Style { colour: look.colour.unwrap_or(style.colour), ..style };
            let at = Placing { a: look.height * look.width, d: look.height, e: left + x, f: foot, ..Placing::AS_IT_IS };
            letters.write(&word, style, own.after(at), into);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texts_codes_are_read() {
        assert_eq!(plain("%%c12 %%p0.1 45%%d %%uTor%%u 50%%% \\U+00D6l %%065"), "Ø12 ±0.1 45° Tor 50% Öl A");
        assert_eq!(plain("100% %%"), "100% %%");
        assert_eq!(plain("%%é"), "%%é");
    }

    fn words(text: &str) -> Vec<String> {
        let word = |piece| match piece {
            Piece::Word(word, _) => word,
            Piece::Space(_) => " ".into(),
            Piece::NewLine => "/".into(),
        };
        pieces(text, 2.0).into_iter().map(word).collect()
    }

    #[test]
    fn a_paragraphs_codes_are_read() {
        assert_eq!(words(r"{\fArial|b0|i0;Halle 3}\PTor \{1\}"), ["Halle", " ", "3", "/", "Tor", " ", "{1}"]);
        assert_eq!(words(r"\A1;\S1/2; \S+0.1^-0.2;"), ["1/2", " ", "+0.1/-0.2"]);
        assert_eq!(words(r"%%c5 %%d \U+2205"), ["Ø5", " ", "°", " ", "∅"]);
        assert_eq!(words("a^Jb^Ic%%"), ["a", "/", "b", " ", "c%%"]);
        assert_eq!(words("\\"), Vec::<String>::new());
        assert_eq!(words("\\H"), Vec::<String>::new());
    }

    #[test]
    fn a_paragraphs_colours_and_heights_end_with_their_braces() {
        let found = pieces(r"a{\H2x;\C1;b}c{\H1;d}", 2.0);
        let looks: Vec<(f64, Option<Colour>)> = found.iter().map(|piece| if let Piece::Word(_, look) = piece { (look.height, look.colour) } else { panic!("only words") }).collect();
        assert_eq!(looks, [(1.0, None), (2.0, Some(Colour::Own([255, 0, 0]))), (1.0, None), (0.5, None)]);
    }
}
