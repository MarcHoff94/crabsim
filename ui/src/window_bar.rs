//! The window bar (issue 336, ADR 0040): a row along the canvas's foot with a button for each
//! window open on the canvas, in the order they were opened, so a window hidden under others is a
//! click away. It shows only while two or more windows are open. The window draws it and says
//! which window is in front; this keeps the order and works out what a click or `gw` reaches.

/// A window on the canvas that the bar can reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarWindow {
    /// An object window, by its instance's stream, as `Inspectors` keys it.
    Object(u64),
    /// The class window, whichever class it shows.
    Class,
    /// The Selected connection window.
    Connection,
    /// The Selected objects window.
    Selection,
    /// The Paths window.
    Paths,
    /// The list of keys.
    Keys,
    /// The model's problems and warnings, from Validate.
    Validation,
    /// A code window, by the number `CodeWindows` gave it (spec issue 339, F2).
    Code(u64),
    /// The window of an MCP server for agents, by the number `McpServers` gave it (spec issue 417).
    McpServer(u64),
    /// The one finding a layout's hall in a drawing (spec issue 416, L11).
    FindHall,
    /// The window of a table that is an attribute of the user's own or lies in a cell of another, by
    /// the number `TableViews` gave it (spec issue 403, T12).
    Table(u64),
}

/// An open window as the bar shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub window: BarWindow,
    /// Its title, as its own title row says it.
    pub title: String,
}

impl Open {
    pub fn new(window: BarWindow, title: impl Into<String>) -> Open {
        Open { window, title: title.into() }
    }

    /// The title on its button, cut to `MAX_LABEL` characters with an ellipsis, so one long name
    /// doesn't take the bar.
    pub fn label(&self) -> String {
        if self.title.chars().count() <= MAX_LABEL {
            return self.title.clone();
        }
        let cut: String = self.title.chars().take(MAX_LABEL - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    }
}

/// The most characters a button's label shows.
pub const MAX_LABEL: usize = 24;

/// The bar's height on the canvas, in logical pixels. The key line sits above it while it shows,
/// and a maximized window stops at its top.
pub const HEIGHT: f32 = 30.0;

/// How far from the bar the pointer still counts as past it, for a window's edge is dragged by a
/// few pixels on either side of it.
const EDGE: f32 = 8.0;

/// How high up a window may go to stay above the bar, whose top is `floor`, all in logical pixels
/// from the top: what keeps it there moves it up, and makes it lower once it can't go further
/// (issue 382). `window` is its top and its bottom, `canvas` the canvas's top, `screen` the screen's,
/// and `pointer` where the pointer is while it is pressed, on this window or anywhere else.
///
/// A window reaching past the bar, as when the bar comes, is pushed up and stops at the canvas's
/// top, unless it was dragged further up. One being dragged goes where it is dragged, except past
/// the bar: there it stays where it is, since a window enlarged down against the bar would
/// otherwise climb instead.
pub fn highest(window: Option<(f32, f32)>, floor: f32, canvas: f32, screen: f32, pointer: Option<f32>) -> f32 {
    let Some((top, bottom)) = window else { return canvas };
    match pointer {
        // A pixel for rounding: one dragged is held to the bar already.
        Some(pointer) if bottom <= floor + 1.0 => {
            if pointer > floor - EDGE { top } else { screen }
        }
        _ => top.min(canvas),
    }
}

/// The open windows, in the order they were opened.
#[derive(Debug, Default)]
pub struct WindowBar {
    open: Vec<Open>,
}

impl WindowBar {
    /// Takes the windows open this frame, in any order: those open before keep their places, and
    /// newly opened ones go to the end, in the order given. A window closed and opened again goes
    /// to the end, as it was opened last.
    pub fn follow(&mut self, now: Vec<Open>) {
        self.open.retain(|open| now.iter().any(|other| other.window == open.window));
        for open in now {
            match self.open.iter_mut().find(|known| known.window == open.window) {
                Some(known) => known.title = open.title,
                None => self.open.push(open),
            }
        }
    }

    /// The open windows, in the order they were opened.
    pub fn windows(&self) -> &[Open] {
        &self.open
    }

    /// Whether the bar shows: only while two or more windows are open, since one window can't be
    /// hidden under another.
    pub fn shows(&self) -> bool {
        self.open.len() >= 2
    }

    /// What `gw` brings to the front: the window after the one in front, in the bar's order,
    /// back to the first after the last; the first when none is in front. With a count, `3gw`,
    /// the third window in the bar, if there are that many.
    pub fn next(&self, front: Option<BarWindow>, count: Option<u32>) -> Option<BarWindow> {
        if let Some(count) = count {
            return self.open.get((count as usize).checked_sub(1)?).map(|open| open.window);
        }
        let at = front.and_then(|front| self.open.iter().position(|open| open.window == front));
        let next = at.map_or(0, |at| (at + 1) % self.open.len().max(1));
        self.open.get(next).map(|open| open.window)
    }

    /// The window in front: of the open windows, the one latest in `back_to_front`, the order
    /// the window's layers are drawn in. None when none of them is in it yet.
    pub fn front(&self, back_to_front: &[BarWindow]) -> Option<BarWindow> {
        back_to_front.iter().rev().find(|window| self.open.iter().any(|open| open.window == **window)).copied()
    }

    /// Every open window but this one, for "Close the others".
    pub fn others(&self, kept: BarWindow) -> Vec<BarWindow> {
        self.open.iter().map(|open| open.window).filter(|window| *window != kept).collect()
    }
}

/// The hover text of a window's button: its whole title, and what the mouse does.
pub fn hover(title: &str) -> String {
    format!("{title}. A click brings it to the front, a middle-click closes it, a right-click offers more.")
}
