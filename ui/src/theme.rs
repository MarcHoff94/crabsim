//! The window's look (ADR 0037, spec issue 297, PR 1): its two themes as named colour roles, the
//! MU classes' colours, the type sizes, and the contrast every pair of them is held to, with no
//! egui types, so it is tested without a window. `main.rs` turns a palette into egui's visuals.
//!
//! Text meets WCAG AA (4.5:1) against every background it's drawn on, in both themes. A state's
//! colour meets 3:1 against the canvas, which stays dark in both themes, so every state keeps one
//! colour throughout the window (`view::rgb`).

/// A colour as sRGB bytes.
pub type Rgb = [u8; 3];

/// The window's two themes. Dark is the default (ADR 0037).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Dark, Theme::Light];

    /// The theme's colours.
    pub fn palette(self) -> &'static Palette {
        match self {
            Theme::Dark => &DARK,
            Theme::Light => &LIGHT,
        }
    }

    /// Its name, as `:theme` takes it and `window.json` keeps it.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

    /// The theme a name stands for, ignoring case and spaces around it.
    pub fn parse(text: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|theme| theme.name().eq_ignore_ascii_case(text.trim()))
    }

    /// The theme kept in `file` (`chat::REMEMBERED_FILE`), Dark when it keeps none.
    pub fn read(file: &std::path::Path) -> Theme {
        crate::chat::read_whole(file)["theme"].as_str().and_then(Theme::parse).unwrap_or_default()
    }

    /// Keeps the theme in `file`, keeping whatever else it holds.
    pub fn write(self, file: &std::path::Path) -> Result<(), String> {
        let mut whole = crate::chat::read_whole(file);
        whole["theme"] = self.name().into();
        crate::chat::write_whole(file, &whole)
    }
}

/// A theme's colours, by what they're for. Every hand-picked colour of the window's panels comes
/// from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    /// Behind everything: the window's own ground, and fields' insides.
    pub window: Rgb,
    /// Panels, docks and the top bar.
    pub panel: Rgb,
    /// Buttons, cards and floating windows, a step up from a panel.
    pub raised: Rgb,
    /// A control under the pointer.
    pub hover: Rgb,
    /// Lines between panels, and separators.
    pub line: Rgb,
    /// A field's or a control's outline, which has to be seen (3:1).
    pub outline: Rgb,
    /// Text.
    pub text: Rgb,
    /// Text that matters less: hints, times, counts.
    pub muted: Rgb,
    /// Links, the open tab, focus.
    pub accent: Rgb,
    /// Behind what is selected.
    pub selection: Rgb,
    /// Text on `selection`.
    pub selection_text: Rgb,
    /// crabsim's mark.
    pub mark: Rgb,
    /// A note, a warning, something undecided.
    pub note: Rgb,
    /// A problem, a refusal, a line not met.
    pub problem: Rgb,
    /// A line met, something done.
    pub met: Rgb,
    /// Something going on: a tool running, an agent working.
    pub working: Rgb,
    /// The notices under the top bar, each behind `notice_text`.
    pub notices: Notices,
    /// Text on a notice.
    pub notice_text: Rgb,
    /// The cards in the chat, each behind `text`.
    pub cards: Cards,
}

/// The grounds of the notices under the top bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notices {
    /// An agent holds the open model.
    pub claim: Rgb,
    /// The models folder can't be opened, or another window has it.
    pub folder: Rgb,
    /// An agent asks for Rust.
    pub rust: Rgb,
    /// The model file changed during a run.
    pub changed: Rgb,
    /// A run halted at a breakpoint.
    pub breakpoint: Rgb,
    /// An error.
    pub error: Rgb,
}

/// The grounds of the chat's cards and messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cards {
    /// The user's own message.
    pub mine: Rgb,
    /// A message waiting to be sent.
    pub waiting: Rgb,
    /// A card asking the user something: a permission, a sign-in, an install.
    pub asking: Rgb,
    /// A request for the user to answer.
    pub request: Rgb,
    /// A plan's checklist.
    pub plan: Rgb,
}

/// The dark theme, from mockup A2 of the UI round.
pub const DARK: Palette = Palette {
    window: hex(0x121418),
    panel: hex(0x181B20),
    raised: hex(0x1F232A),
    hover: hex(0x2A2F37),
    line: hex(0x2C313A),
    outline: hex(0x737C8C),
    text: hex(0xE8EAED),
    muted: hex(0xA9B0BB),
    accent: hex(0x4EA8FF),
    selection: hex(0x1C3350),
    selection_text: hex(0xCFE5FF),
    mark: hex(0xF08A3C),
    note: hex(0xF5C26B),
    problem: hex(0xFF8A8E),
    met: hex(0x5FD38D),
    working: hex(0x7DBBFF),
    notices: Notices {
        claim: hex(0x3B2E5E),
        folder: hex(0x5A4210),
        rust: hex(0x1F4A36),
        changed: hex(0x1C3A5C),
        breakpoint: hex(0x5C3414),
        error: hex(0x6B1E22),
    },
    notice_text: hex(0xFFFFFF),
    cards: Cards { mine: hex(0x24344A), waiting: hex(0x22262E), asking: hex(0x3A3020), request: hex(0x1E3238), plan: hex(0x1F3329) },
};

/// The light theme. The canvas stays dark in it, so a state keeps its colour.
pub const LIGHT: Palette = Palette {
    window: hex(0xF3F4F6),
    panel: hex(0xFFFFFF),
    raised: hex(0xECEEF1),
    hover: hex(0xE1E4E9),
    line: hex(0xD3D7DE),
    outline: hex(0x727A87),
    text: hex(0x16191E),
    muted: hex(0x4F5763),
    accent: hex(0x0A5FC2),
    selection: hex(0xD6E8FF),
    selection_text: hex(0x0A3F80),
    mark: hex(0x9F440A),
    note: hex(0x845000),
    problem: hex(0xB3261E),
    met: hex(0x1B7340),
    working: hex(0x0A5FC2),
    notices: Notices {
        claim: hex(0xECE4FF),
        folder: hex(0xFFF1D6),
        rust: hex(0xDDF3E6),
        changed: hex(0xDCEBFF),
        breakpoint: hex(0xFFE6D1),
        error: hex(0xFFE0E0),
    },
    notice_text: hex(0x16191E),
    cards: Cards { mine: hex(0xDCEBFF), waiting: hex(0xECEEF1), asking: hex(0xFFF1D6), request: hex(0xDDF1F4), plan: hex(0xDDF3E6) },
};

/// The canvas's ground, the same in both themes.
pub const CANVAS: Rgb = DARK.window;

/// Text drawn on the canvas: names, counts and labels.
pub const CANVAS_TEXT: Rgb = DARK.text;

/// What the window's text is drawn at, in points: never smaller (ADR 0037).
pub const TEXT_SIZE: f32 = 14.0;

/// A heading's size, in points.
pub const HEADING_SIZE: f32 = 18.0;

const _: () = assert!(TEXT_SIZE >= 14.0 && HEADING_SIZE > TEXT_SIZE, "text is never smaller than 14 points");

/// The colours MU classes are drawn in, in the order of their MU kinds, starting again after the
/// last. Light, so they stand apart from the states' colours under them, and each framed by
/// `MU_FRAME`.
pub const MU_COLOURS: [Rgb; 8] =
    [hex(0xF2F2EC), hex(0x8CC8FF), hex(0xFFC27A), hex(0xC8B6FF), hex(0x9EE6B8), hex(0xFFA8C5), hex(0xF0E68C), hex(0x8BE0E6)];

/// The frame around every MU drawn, so it shows on any state's colour.
pub const MU_FRAME: Rgb = hex(0x121418);

/// The colour of the MU kind numbered `kind`.
pub fn mu_colour(kind: usize) -> Rgb {
    MU_COLOURS[kind % MU_COLOURS.len()]
}

const fn hex(value: u32) -> Rgb {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

/// A colour's relative luminance, as WCAG 2 defines it.
pub fn luminance(colour: Rgb) -> f64 {
    let channel = |byte: u8| {
        let value = f64::from(byte) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(colour[0]) + 0.7152 * channel(colour[1]) + 0.0722 * channel(colour[2])
}

/// The contrast ratio of two colours, as WCAG 2 defines it: from 1 (the same) to 21 (black on
/// white).
pub fn contrast(one: Rgb, other: Rgb) -> f64 {
    let (a, b) = (luminance(one), luminance(other));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A colour of floats from 0 to 1 as bytes, as `view::rgb` gives a state's.
pub fn from_floats(colour: [f32; 3]) -> Rgb {
    colour.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Dark ink for text drawn on a canvas object's colour.
pub const INK_DARK: Rgb = hex(0x0E0F12);

/// Light ink for text drawn on a canvas object's colour.
pub const INK_LIGHT: Rgb = hex(0xFFFFFF);

/// The ink that reads best on `fill`, such as an object's count drawn on its state's colour.
pub fn ink_on(fill: Rgb) -> Rgb {
    if contrast(INK_DARK, fill) >= contrast(INK_LIGHT, fill) { INK_DARK } else { INK_LIGHT }
}
