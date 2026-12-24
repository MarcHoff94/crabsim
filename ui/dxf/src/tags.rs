//! A DXF as a stream of records. A DXF is pairs of a group code and a value, two lines of text
//! each, or both as bytes in a binary DXF. A pair with the code 0 begins a record: a section, a
//! table's entry or an entity, which the pairs up to the next 0 describe. Records are read one at
//! a time into the same buffers, so reading takes no more memory for a larger file.

use std::borrow::Cow;
use std::io::{BufRead, Read};

/// The longest line read: real ones have at most a few thousand characters.
const LONGEST_LINE: u64 = 1 << 20;

/// What a binary DXF begins with.
const BINARY: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

#[derive(Debug, Clone, Copy)]
enum Value {
    /// Its bytes in the record.
    Text { start: usize, end: usize },
    /// A number from a binary file.
    Number(f64),
}

#[derive(Debug, Clone, Copy)]
struct Tag {
    code: i32,
    value: Value,
}

/// How a file's texts are written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Encoding(&'static encoding_rs::Encoding);

impl Default for Encoding {
    fn default() -> Encoding {
        Encoding(encoding_rs::WINDOWS_1252)
    }
}

impl Encoding {
    /// The one a header names in `$DWGCODEPAGE`, such as `ANSI_1252`.
    pub(crate) fn named(code_page: &str) -> Encoding {
        let number = code_page.rsplit('_').next().unwrap_or_default();
        let label = match number {
            "932" => "shift_jis".to_string(),
            "936" => "gbk".to_string(),
            "949" => "euc-kr".to_string(),
            "950" => "big5".to_string(),
            "1361" => "euc-kr".to_string(),
            number => format!("windows-{number}"),
        };
        encoding_rs::Encoding::for_label(label.as_bytes()).map(Encoding).unwrap_or_default()
    }

    fn decode<'a>(self, bytes: &'a [u8]) -> Cow<'a, str> {
        // UTF-8 since AutoCAD 2007, and from many other programs whatever version they claim. Text
        // in a code page that reads as UTF-8 by chance is next to impossible.
        match std::str::from_utf8(bytes) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => self.0.decode_without_bom_handling(bytes).0,
        }
    }
}

/// One record: what it is, such as `LINE`, and the pairs that describe it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Record {
    pub(crate) kind: String,
    tags: Vec<Tag>,
    bytes: Vec<u8>,
    pub(crate) encoding: Encoding,
}

impl Record {
    fn begin(&mut self, kind: &str) {
        self.kind.clear();
        self.kind.push_str(kind);
        self.tags.clear();
        self.bytes.clear();
    }

    fn push_text(&mut self, code: i32, text: &[u8]) {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(text);
        self.tags.push(Tag { code, value: Value::Text { start, end: self.bytes.len() } });
    }

    pub(crate) fn len(&self) -> usize {
        self.tags.len()
    }

    /// The code of the pair at `at`, or a code no pair has past the last one.
    pub(crate) fn code(&self, at: usize) -> i32 {
        self.tags.get(at).map_or(-1, |tag| tag.code)
    }

    /// The number at `at`, or 0 where there is none.
    pub(crate) fn number_at(&self, at: usize) -> f64 {
        self.tags.get(at).and_then(|tag| self.as_number(tag)).unwrap_or_default()
    }

    pub(crate) fn text_at(&self, at: usize) -> Cow<'_, str> {
        match self.tags.get(at).map(|tag| tag.value) {
            Some(Value::Text { start, end }) => self.encoding.decode(&self.bytes[start..end]),
            Some(Value::Number(number)) => Cow::Owned(number.to_string()),
            None => Cow::Borrowed(""),
        }
    }

    fn as_number(&self, tag: &Tag) -> Option<f64> {
        let number = match tag.value {
            Value::Number(number) => number,
            Value::Text { start, end } => std::str::from_utf8(self.bytes[start..end].trim_ascii()).ok()?.parse().ok()?,
        };
        number.is_finite().then_some(number)
    }

    fn first(&self, code: i32) -> Option<usize> {
        self.tags.iter().position(|tag| tag.code == code)
    }

    /// The first number with this code, if it has one that can be read.
    pub(crate) fn number(&self, code: i32) -> Option<f64> {
        self.as_number(&self.tags[self.first(code)?])
    }

    pub(crate) fn integer(&self, code: i32) -> Option<i64> {
        self.number(code).map(|number| number as i64)
    }

    pub(crate) fn text(&self, code: i32) -> Option<Cow<'_, str>> {
        self.first(code).map(|at| self.text_at(at))
    }

    /// Every number with this code, in order.
    pub(crate) fn numbers(&self, code: i32) -> impl Iterator<Item = f64> {
        self.tags.iter().filter(move |tag| tag.code == code).map(|tag| self.as_number(tag).unwrap_or_default())
    }

    /// The point whose x has the code `code` and y the code 10 above it.
    pub(crate) fn point(&self, code: i32) -> Option<[f64; 2]> {
        Some([self.number(code)?, self.number(code + 10).unwrap_or_default()])
    }

    /// Every point whose x has the code `code`, in order.
    pub(crate) fn points(&self, code: i32) -> Vec<[f64; 2]> {
        let mut points: Vec<[f64; 2]> = Vec::new();
        for tag in &self.tags {
            if tag.code == code {
                points.push([self.as_number(tag).unwrap_or_default(), 0.0]);
            } else if tag.code == code + 10 && let Some(point) = points.last_mut() {
                point[1] = self.as_number(tag).unwrap_or_default();
            }
        }
        points
    }
}

/// How the pairs of the file are written.
enum Form {
    Text,
    /// A binary DXF, whose codes take two bytes since AutoCAD R13 and one before.
    Binary { wide: bool },
}

pub(crate) struct Records<R> {
    from: R,
    form: Form,
    /// The line read last, for a refusal to name.
    line: u64,
    /// The kind of the record that begins next, once its 0 was read.
    next: Option<String>,
    buffer: Vec<u8>,
    /// Whether the file ended without saying so.
    pub(crate) broke_off: bool,
}

/// Why a file can't be read as a DXF.
pub(crate) enum Unread {
    Io(std::io::Error),
    NotDxf(String),
}

impl From<std::io::Error> for Unread {
    fn from(error: std::io::Error) -> Unread {
        Unread::Io(error)
    }
}

impl<R: BufRead> Records<R> {
    pub(crate) fn new(mut from: R) -> Result<Records<R>, Unread> {
        let start = from.fill_buf()?;
        let form = if start.starts_with(BINARY) {
            // The first pair is `0 SECTION`, or a comment's 999.
            let wide = start.get(BINARY.len() + 1).is_none_or(|byte| !byte.is_ascii_alphabetic());
            from.consume(BINARY.len());
            Form::Binary { wide }
        } else {
            if start.starts_with(b"\xef\xbb\xbf") {
                from.consume(3);
            }
            Form::Text
        };
        let mut records = Records { from, form, line: 0, next: None, buffer: Vec::new(), broke_off: false };
        // Up to the first record, only comments.
        let mut before = Record::default();
        records.pairs(&mut before)?;
        Ok(records)
    }

    /// Reads the next record into `record`. Whether there was one: a file ends with `EOF`.
    pub(crate) fn next(&mut self, record: &mut Record) -> Result<bool, Unread> {
        let Some(kind) = self.next.take() else {
            self.broke_off = true;
            return Ok(false);
        };
        if kind == "EOF" {
            return Ok(false);
        }
        record.begin(&kind);
        self.pairs(record)?;
        Ok(true)
    }

    /// Reads pairs into `record` up to the 0 that begins the next record.
    fn pairs(&mut self, record: &mut Record) -> Result<(), Unread> {
        loop {
            let more = match self.form {
                Form::Text => self.text_pair(record)?,
                Form::Binary { wide } => self.binary_pair(wide, record)?,
            };
            if !more {
                return Ok(());
            }
        }
    }

    /// The next line without its end, or `None` at the end of the file.
    fn read_line(&mut self) -> Result<Option<()>, Unread> {
        self.buffer.clear();
        let read = (&mut self.from).take(LONGEST_LINE).read_until(b'\n', &mut self.buffer)?;
        if read as u64 == LONGEST_LINE {
            return Err(Unread::NotDxf(format!("line {} is too long for a DXF", self.line + 1)));
        }
        self.line += 1;
        while matches!(self.buffer.last(), Some(b'\n' | b'\r')) {
            self.buffer.pop();
        }
        Ok((read > 0).then_some(()))
    }

    /// One pair of lines. False once the next record begins or the file ends.
    fn text_pair(&mut self, record: &mut Record) -> Result<bool, Unread> {
        if self.read_line()?.is_none() {
            return Ok(false);
        }
        let code = std::str::from_utf8(self.buffer.trim_ascii()).ok().and_then(|code| code.parse::<i32>().ok());
        let Some(code) = code else {
            // Blank lines after the end are common.
            if self.buffer.trim_ascii().is_empty() && self.next.is_none() && self.from.fill_buf()?.trim_ascii().is_empty() {
                return Ok(false);
            }
            return Err(Unread::NotDxf(format!("line {} should be a group code, a whole number", self.line)));
        };
        if self.read_line()?.is_none() {
            return Ok(false);
        }
        if code == 0 {
            self.next = Some(String::from_utf8_lossy(self.buffer.trim_ascii()).to_ascii_uppercase());
            return Ok(false);
        }
        record.push_text(code, &self.buffer);
        Ok(true)
    }

    fn bytes<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Unread> {
        let mut bytes = [0; N];
        match self.from.read_exact(&mut bytes) {
            Ok(()) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// One pair of a binary file. False once the next record begins or the file ends.
    fn binary_pair(&mut self, wide: bool, record: &mut Record) -> Result<bool, Unread> {
        let code = if wide {
            self.bytes::<2>()?.map(|bytes| i32::from(i16::from_le_bytes(bytes)))
        } else {
            match self.bytes::<1>()? {
                // Codes from 255 are written out after a 255.
                Some([255]) => self.bytes::<2>()?.map(|bytes| i32::from(i16::from_le_bytes(bytes))),
                other => other.map(|[byte]| i32::from(byte)),
            }
        };
        let Some(code) = code else { return Ok(false) };
        let number = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => self.bytes::<8>()?.map(f64::from_le_bytes),
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => self.bytes::<2>()?.map(|bytes| f64::from(i16::from_le_bytes(bytes))),
            90..=99 | 420..=429 | 440..=459 | 1071 => self.bytes::<4>()?.map(|bytes| f64::from(i32::from_le_bytes(bytes))),
            160..=169 => self.bytes::<8>()?.map(|bytes| i64::from_le_bytes(bytes) as f64),
            290..=299 => self.bytes::<1>()?.map(|[byte]| f64::from(byte)),
            310..=319 | 1004 => {
                // Data of no use to a drawing.
                let Some([length]) = self.bytes::<1>()? else { return Ok(false) };
                std::io::copy(&mut (&mut self.from).take(length.into()), &mut std::io::sink())?;
                return Ok(true);
            }
            0..=9 | 100..=109 | 300..=309 | 320..=369 | 390..=399 | 410..=419 | 430..=439 | 470..=481 | 999..=1009 => {
                self.buffer.clear();
                let read = (&mut self.from).take(LONGEST_LINE).read_until(0, &mut self.buffer)?;
                if self.buffer.pop() != Some(0) {
                    return if read as u64 == LONGEST_LINE { Err(Unread::NotDxf("a text in it never ends".into())) } else { Ok(false) };
                }
                if code == 0 {
                    self.next = Some(String::from_utf8_lossy(&self.buffer).to_ascii_uppercase());
                    return Ok(false);
                }
                record.push_text(code, &self.buffer);
                return Ok(true);
            }
            _ => return Err(Unread::NotDxf(format!("it has the group code {code}, which no DXF has"))),
        };
        let Some(number) = number else { return Ok(false) };
        record.tags.push(Tag { code, value: Value::Number(number) });
        Ok(true)
    }
}
