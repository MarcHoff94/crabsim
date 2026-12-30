//! The icon rail at the window's left and the panel beside it (ADR 0037, spec issue 297, PR 3):
//! which place is open, if any, and how wide the panel is, kept per user in `window.json`, with no
//! egui types, so it is tested without a window. `window.rs` draws them.
//!
//! The rail holds the places for finding things: the Study, the project's Models, the Libraries
//! of classes, MU classes and code, with the macros, the Layout with its drawings, the model's History, and Settings at its foot. Clicking the
//! open place's icon folds the panel, and the canvas takes the room.

/// A place on the rail, each with a panel of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Study,
    Models,
    Libraries,
    Layout,
    History,
    Settings,
}

impl Place {
    /// The places from the rail's top, Settings last, at its foot.
    pub const ALL: [Place; 6] = [Place::Study, Place::Models, Place::Libraries, Place::Layout, Place::History, Place::Settings];

    /// Its name, as the panel's heading and `window.json` give it.
    pub fn name(self) -> &'static str {
        match self {
            Place::Study => "Study",
            Place::Models => "Models",
            Place::Libraries => "Libraries",
            Place::Layout => "Layout",
            Place::History => "History",
            Place::Settings => "Settings",
        }
    }

    /// What it holds, in a sentence, for the rail's hover text.
    pub fn hint(self) -> &'static str {
        match self {
            Place::Study => "What the model must do, and where it stands.",
            Place::Models => "The project's model files. Click one to open it.",
            Place::Libraries => "This model's classes and code, crabsim's own and the libraries it uses. Drag a class onto the canvas.",
            Place::Layout => "The CAD drawings a model stands on. Add a DXF, switch its layers and put it in its place.",
            Place::History => "The open model's changes, newest first, with who made each.",
            Place::Settings => "Theme, keys, MCP servers for agents, and the agents holding or blocked from the project's models.",
        }
    }

    /// The place a name stands for, ignoring case.
    pub fn parse(text: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|place| place.name().eq_ignore_ascii_case(text.trim()))
    }
}

/// The rail's width in points.
pub const RAIL_WIDTH: f32 = 56.0;

/// The rail's state: the place whose panel is open, if any, and the panel's width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeftPanel {
    pub open: Option<Place>,
    width: f32,
}

impl Default for LeftPanel {
    fn default() -> LeftPanel {
        LeftPanel { open: Some(Place::Models), width: LeftPanel::DEFAULT_WIDTH }
    }
}

impl LeftPanel {
    /// The panel's width to start with, and the narrowest and widest it can be dragged to: at its
    /// widest, with the rail and the chat at its narrowest, a window 1,000 points wide still
    /// leaves the canvas 200.
    pub const DEFAULT_WIDTH: f32 = 260.0;
    pub const LEAST: f32 = 200.0;
    pub const MOST: f32 = 400.0;

    /// The panel's width, within `LEAST` and `MOST`.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Sets the width, kept within `LEAST` and `MOST`. Returns whether it changed.
    pub fn set_width(&mut self, width: f32) -> bool {
        let width = if width.is_finite() { width.clamp(LeftPanel::LEAST, LeftPanel::MOST) } else { LeftPanel::DEFAULT_WIDTH };
        let changed = (width - self.width).abs() >= 0.5;
        self.width = width;
        changed
    }

    /// A click on `place`'s icon: opens its panel, or folds the panel when it is the one open.
    pub fn click(&mut self, place: Place) {
        self.open = if self.open == Some(place) { None } else { Some(place) };
    }

    /// Opens `place`'s panel, as a key or a link does, whatever was open.
    pub fn show(&mut self, place: Place) {
        self.open = Some(place);
    }

    /// The rail's state kept in `file` (`chat::REMEMBERED_FILE`), the default when it keeps none.
    pub fn read(file: &std::path::Path) -> LeftPanel {
        let whole = crate::chat::read_whole(file);
        let kept = &whole["left_panel"];
        if kept.is_null() {
            return LeftPanel::default();
        }
        let mut panel = LeftPanel { open: kept["open"].as_str().and_then(Place::parse), width: LeftPanel::DEFAULT_WIDTH };
        if let Some(width) = kept["width"].as_f64() {
            panel.set_width(width as f32);
        }
        panel
    }

    /// Keeps the rail's state in `file`, keeping whatever else it holds.
    pub fn write(&self, file: &std::path::Path) -> Result<(), String> {
        let mut whole = crate::chat::read_whole(file);
        whole["left_panel"] = serde_json::json!({ "open": self.open.map(Place::name), "width": self.width });
        crate::chat::write_whole(file, &whole)
    }
}
