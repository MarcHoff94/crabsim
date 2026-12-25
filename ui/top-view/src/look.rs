//! The colours a view from above draws a model in, as red, green and blue from 0 to 1, with how
//! solid it is for what lies over other things.

/// A colour with how solid it is, from 0 to 1.
pub type Colour = [f32; 4];

/// The canvas's ground, the same in both of the window's themes.
pub const CANVAS: [u8; 3] = [0x12, 0x14, 0x18];
/// An object while no run gives it a state.
pub const NO_STATE: [f32; 3] = [0.380, 0.416, 0.459];
/// A Table's or List's icon: the ground of its cells, and the grid over them.
pub const TABLE: [f32; 3] = [0.106, 0.180, 0.263];
pub const TABLE_GRID: Colour = [0.400, 0.690, 1.0, 1.0];
/// A connection's arrow.
pub const CONNECTION: Colour = [0.65, 0.67, 0.75, 0.6];
/// The arrow along a conveyor saying which way it goes: faint, under its MUs.
pub const BELT_DIRECTION: Colour = [1.0, 1.0, 1.0, 0.35];
/// The way straight across a cross conveyor: fainter still, so its side arrows stand out.
pub const STRAIGHT_WAY: Colour = [1.0, 1.0, 1.0, 0.18];
/// The dashed outline of an object whose class can't be worked out.
pub const PLACEHOLDER: Colour = [0.85, 0.87, 0.95, 0.8];
/// An object's name under it.
pub const NAME: [u8; 3] = [211, 211, 211];
/// What is written along a conveyor: its rises, helices and heights.
pub const PATH_LABEL: [u8; 3] = [200, 200, 140];
/// Where a cross conveyor's exit leads, written beside it.
pub const EXIT_LABEL: [u8; 3] = [150, 200, 230];

/// The hall's outline: its walls.
pub const WALLS: Colour = [0.80, 0.83, 0.90, 0.9];
/// A pillar, drawn over the objects, so that one standing on it shows.
pub const PILLAR: Colour = [1.0, 0.62, 0.11, 1.0];
/// An area kept clear, drawn under the objects, and its edge.
pub const KEEP_CLEAR: Colour = [0.96, 0.76, 0.42, 0.13];
pub const KEEP_CLEAR_EDGE: Colour = [0.96, 0.76, 0.42, 0.6];
/// The outline of an object that doesn't fit in the hall.
pub const MISFIT: Colour = [1.0, 0.36, 0.40, 1.0];
