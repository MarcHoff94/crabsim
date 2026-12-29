//! The list one can pick from or type in (ADR 0045, spec issue 408, V1): every long list of
//! objects, classes, attributes, figures or functions in the window is one. A click opens the whole
//! list, typing narrows it, and only a name in it is ever taken. What is worked out here, the
//! window draws (`pick_field.rs`). Plain Rust with no egui types, so it is tested without a window.
//!
//! The entries are asked for when a list opens and narrowed when something is typed, never each
//! frame, so a model of thousands of objects costs a frame no more than a small one.

use std::ops::Range;
use std::sync::Arc;

/// One thing a list offers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// What choosing it gives, such as a class's whole path.
    pub value: String,
    /// The name it shows and is found by.
    pub name: String,
    /// What tells it apart, in a few words beside its name: an object's class, what a figure means.
    pub says: String,
}

impl Entry {
    pub fn new(name: impl Into<String>, says: impl Into<String>) -> Entry {
        let name = name.into();
        Entry { value: name.clone(), name, says: says.into() }
    }

    /// One that shows as something else than what it gives, such as a class by its own name.
    pub fn shown(value: impl Into<String>, name: impl Into<String>, says: impl Into<String>) -> Entry {
        Entry { value: value.into(), name: name.into(), says: says.into() }
    }
}

impl From<&str> for Entry {
    fn from(name: &str) -> Entry {
        Entry::new(name, "")
    }
}

/// What a list offers, shared by every field that offers the same.
pub type Entries = Arc<Vec<Entry>>;

/// How the entry giving `value` shows, or the value itself when none does.
pub fn shown_as<'a>(entries: &'a [Entry], value: &'a str) -> &'a str {
    entries.iter().find(|entry| entry.value == value).map_or(value, |entry| &entry.name)
}

/// A character as names are compared: whatever its case, a space standing for `_` too.
fn folded(c: char) -> char {
    if c == '_' { ' ' } else { c.to_lowercase().next().unwrap_or(c) }
}

/// Where in `name` what was typed stands, as the entry's name marks it.
pub fn matched(name: &str, typed: &str) -> Option<Range<usize>> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Some(0..0);
    }
    name.char_indices().find_map(|(start, _)| {
        let mut rest = name[start..].char_indices();
        for wanted in typed.chars() {
            let (_, found) = rest.next()?;
            if folded(found) != folded(wanted) {
                return None;
            }
        }
        Some(start..start + rest.next().map_or(name.len() - start, |(at, _)| at))
    })
}

/// Whether `typed` is the whole of `name`, as names are compared.
fn is_all_of(name: &str, typed: &str) -> bool {
    name.chars().map(folded).eq(typed.trim().chars().map(folded))
}

/// The entries whose name holds what was typed, by place: the name itself first, then those
/// beginning with it, then the rest, each in the list's order.
pub fn narrowed(entries: &[Entry], typed: &str) -> Vec<usize> {
    if typed.trim().is_empty() {
        return (0..entries.len()).collect();
    }
    let (mut whole, mut beginning, mut holding) = (Vec::new(), Vec::new(), Vec::new());
    for (place, entry) in entries.iter().enumerate() {
        match matched(&entry.name, typed) {
            Some(at) if at.start > 0 => holding.push(place),
            Some(at) if at.end == entry.name.len() => whole.push(place),
            Some(_) => beginning.push(place),
            None => {}
        }
    }
    whole.append(&mut beginning);
    whole.append(&mut holding);
    whole
}

/// How a list's field was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaving {
    Enter,
    /// Tab, or Shift+Tab: takes the marked entry and goes on.
    Tab,
    Esc,
    /// A click somewhere else.
    Elsewhere,
}

/// What leaving a list gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// The entry at this place.
    Takes(usize),
    /// What was there stays.
    Keeps,
    /// What was there stays, since what was typed names nothing in the list.
    Unknown(String),
}

/// An open list: what it offers, what was typed and which entry is marked.
#[derive(Debug, Clone, Default)]
pub struct Picking {
    entries: Entries,
    typed: String,
    /// The entries that hold what was typed, by place, in the order they show.
    shown: Vec<usize>,
    /// Which of `shown` is marked.
    marked: usize,
    /// Whether the user marked another entry than the list opened on.
    moved: bool,
}

impl Picking {
    /// The whole list, open on the entry giving `current`.
    pub fn open(entries: Entries, current: &str) -> Picking {
        let shown: Vec<usize> = (0..entries.len()).collect();
        let marked = entries.iter().position(|entry| entry.value == current).unwrap_or(0);
        Picking { entries, typed: String::new(), shown, marked, moved: false }
    }

    /// The list narrowed to `typed` from the start, as in a field that holds more than one name.
    pub fn narrowed_to(entries: Entries, typed: &str) -> Picking {
        let mut picking = Picking::open(entries, "");
        picking.narrow(typed);
        picking
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// Narrows the list to what is typed now, its first entry marked. Typed as before, nothing
    /// changes.
    pub fn narrow(&mut self, typed: &str) {
        if typed == self.typed {
            return;
        }
        self.typed = typed.to_string();
        self.shown = narrowed(&self.entries, typed);
        self.marked = 0;
        self.moved = false;
    }

    /// How many entries show.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The entry showing in `row`.
    pub fn row(&self, row: usize) -> Option<&Entry> {
        self.entries.get(*self.shown.get(row)?)
    }

    /// Which entry shows in `row`, for `entry`.
    pub fn place(&self, row: usize) -> Option<usize> {
        self.shown.get(row).copied()
    }

    pub fn entry(&self, place: usize) -> Option<&Entry> {
        self.entries.get(place)
    }

    /// Whether the user marked another entry than it opened on.
    pub fn moved(&self) -> bool {
        self.moved
    }

    /// The row marked.
    pub fn marked(&self) -> usize {
        self.marked
    }

    /// Marks the row under the pointer.
    pub fn mark(&mut self, row: usize) {
        if row < self.shown.len() && row != self.marked {
            self.marked = row;
            self.moved = true;
        }
    }

    /// Marks the entry this many rows on, or back, stopping at the ends.
    pub fn step(&mut self, by: isize) {
        self.mark(self.marked.saturating_add_signed(by).min(self.shown.len().saturating_sub(1)));
    }

    /// What leaving it gives. Tab through a field where nothing was typed or marked takes
    /// nothing, and a click elsewhere takes only a name typed whole.
    pub fn leave(&self, how: Leaving) -> Left {
        let typed = self.typed.trim();
        let marked = || self.shown.get(self.marked).map_or(Left::Unknown(typed.to_string()), |&place| Left::Takes(place));
        match how {
            Leaving::Esc => Left::Keeps,
            _ if self.entries.is_empty() && typed.is_empty() => Left::Keeps,
            Leaving::Enter => marked(),
            Leaving::Tab if typed.is_empty() && !self.moved => Left::Keeps,
            Leaving::Tab => marked(),
            Leaving::Elsewhere if typed.is_empty() => Left::Keeps,
            Leaving::Elsewhere => match self.shown.iter().find(|&&place| is_all_of(&self.entries[place].name, typed)) {
                Some(&place) => Left::Takes(place),
                None => Left::Unknown(typed.to_string()),
            },
        }
    }
}
