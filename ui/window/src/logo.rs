//! crabsim's logo in the window: the wordmark in the top bar and on an empty canvas, and the
//! window's icon. The pictures are rendered from the brand kit's SVGs in `assets/` (how is in
//! `ui/logo/README.md`), built into the binary and decoded here, so this module has no egui types
//! and is tested without a window. `window.rs` draws them.

use crate::theme::Theme;

/// The window's icon: the mark on its dark rounded square, 128 pixels a side.
pub const ICON: &[u8] = include_bytes!("../../logo/icon.png");

/// The wordmark with white "rab", for a dark ground, 44 pixels high.
const WORDMARK_DARK: &[u8] = include_bytes!("../../logo/wordmark-dark-44.png");

/// The wordmark with dark "rab", for a light ground, 44 pixels high.
const WORDMARK_LIGHT: &[u8] = include_bytes!("../../logo/wordmark-light-44.png");

/// The wordmark on the canvas, which is dark in both themes, 144 pixels high.
pub const CANVAS_WORDMARK: &[u8] = include_bytes!("../../logo/wordmark-dark-144.png");

/// The wordmark's height in the top bar, in points: half its pixels, so it stays sharp on a
/// screen of two pixels a point.
pub const BAR_HEIGHT: f32 = 22.0;

/// The wordmark's height on an empty canvas, in points.
pub const CANVAS_HEIGHT: f32 = 72.0;

/// The wordmark for the top bar in `theme`.
pub fn bar_wordmark(theme: Theme) -> &'static [u8] {
    match theme {
        Theme::Dark => WORDMARK_DARK,
        Theme::Light => WORDMARK_LIGHT,
    }
}

/// A picture decoded.
#[derive(Debug, Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel, row by row from the top: red, green, blue and alpha, not premultiplied.
    pub rgba: Vec<u8>,
}

impl Pixels {
    /// The width over the height, to draw it at a height without stretching it.
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height as f32
    }
}

/// Decodes one of the pictures above.
pub fn decode(png: &[u8]) -> Result<Pixels, String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|error| error.to_string())?.into_rgba8();
    Ok(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
}
