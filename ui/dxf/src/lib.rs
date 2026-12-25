//! Reads a DXF, the CAD drawing a layout shows under a model (ADR 0046, spec issue 416, L3), into
//! a [`Picture`]: per layer the lines and filled triangles to draw, in the drawing's colours, with
//! its line types, hatches, texts and blocks worked out. It is seen from above, as the model is.
//!
//! crabsim reads DXF itself since the libraries tried leave out hatches or take several times as
//! long and as much memory (`docs/design/drawings.md` has the figures). Reading is one pass that
//! keeps only the blocks and what is drawn, never panics on a broken file, and gives up on a file
//! that would never end. Nothing here knows the window or Bevy.

mod colours;
mod curves;
mod hatch;
mod parts;
mod picture;
mod read;
mod shapes;
mod tags;
mod text;

pub use colours::Rgb;
pub use parts::{Contents, LayerName, Part, What};
pub use picture::{Bounds, Corner, Layer, Picture};

use std::io::BufRead;
use std::sync::atomic::AtomicBool;

/// How a drawing is to be read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Reading<'a> {
    /// How many metres one unit of the drawing is, for curves as smooth as the closest view needs
    /// and no smoother. Left out, the one the drawing names.
    pub metres: Option<f64>,
    /// Set to stop reading.
    pub cancel: Option<&'a AtomicBool>,
}

/// Reads the DXF in `from`, or says why it can't be shown.
pub fn read(from: impl BufRead, reading: Reading) -> Result<Picture, String> {
    Ok(read::read(from, reading, false)?.picture)
}

/// Reads the DXF in `from` as [`read`] does, and keeps what its layers hold beside the picture.
/// That takes two to three times the memory, so it is for who looks for something in the drawing.
pub fn read_contents(from: impl BufRead, reading: Reading) -> Result<Contents, String> {
    read::read(from, reading, true)
}

/// The units crabsim knows by their number in a DXF's `$INSUNITS`, with their names as a layout
/// file writes them and how many metres each is.
const METRES: [(i64, &str, f64); 8] = [
    (1, "in", 0.0254),
    (2, "ft", 0.3048),
    (4, "mm", 0.001),
    (5, "cm", 0.01),
    (6, "m", 1.0),
    (7, "km", 1000.0),
    (14, "dm", 0.1),
    // The foot of American surveyors, two millionths longer.
    (21, "ft", 0.3048),
];
