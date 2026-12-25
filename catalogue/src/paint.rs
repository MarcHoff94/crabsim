//! Painting a view from above into pixels, for `draw_model`: shapes, lines and text placed in
//! metres on the floor, with the ruler that says where they are, and the image as a PNG. It knows
//! nothing of models.

use crabsim_top_view::look::{Colour, CANVAS, NAME};
use crabsim_top_view::{Point, Rect};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Shader, Stroke, Transform};
use ttf_parser::{Face, OutlineBuilder};

/// The longest an image's side is, in pixels: what a vision model takes without shrinking it.
pub(crate) const LONGEST: f64 = 1568.0;
/// The most pixels a metre takes, so a picture of one Station isn't a wall of pixels.
const CLOSEST: f64 = 60.0;
/// Room for the ruler's numbers, left and below.
const RULER: Point = Point { x: 46.0, y: 24.0 };
/// Room at the other two sides.
const EDGE: f64 = 8.0;
/// How high names are written, in pixels: still legible to a vision model.
pub(crate) const TEXT: f32 = 14.0;
/// The least distance between two of the ruler's lines, in pixels.
const RULER_STEP: f64 = 80.0;
const RULER_LINE: Colour = [1.0, 1.0, 1.0, 0.05];
const RULER_TEXT: Colour = [0.62, 0.65, 0.70, 1.0];

/// The window's own font, so both write alike.
static INTER: &[u8] = include_bytes!("../../ui/fonts/Inter-Regular.ttf");

/// An image of an area of the floor, being painted.
pub(crate) struct Painter {
    pixels: Pixmap,
    area: Rect,
    scale: f64,
    font: Face<'static>,
    /// Where text is, as left, top, right and bottom in pixels, so that none covers another.
    taken: Vec<[f32; 4]>,
}

impl Painter {
    /// An empty image of `area`, as large as it may be.
    pub(crate) fn new(area: Rect) -> Painter {
        let (width, height) = ((area.max.x - area.min.x).max(0.1), (area.max.y - area.min.y).max(0.1));
        let fits = ((LONGEST - RULER.x - EDGE) / width).min((LONGEST - RULER.y - EDGE) / height);
        let scale = fits.min(CLOSEST);
        // An area too large to have a size, as no real floor is, gives an image all the same.
        let pixels = |metres: f64, room: f64| ((metres * scale).ceil() + room).clamp(64.0, LONGEST) as u32;
        let mut pixels = Pixmap::new(pixels(width, RULER.x + EDGE), pixels(height, RULER.y + EDGE)).expect("an image has a size");
        let [r, g, b] = CANVAS;
        pixels.fill(Color::from_rgba8(r, g, b, 255));
        Painter { pixels, area, scale, font: Face::parse(INTER, 0).expect("the window's font is one"), taken: Vec::new() }
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.pixels.width(), self.pixels.height())
    }

    pub(crate) fn pixels_per_metre(&self) -> f64 {
        self.scale
    }

    /// Where a place on the floor is in the image.
    fn at(&self, point: Point) -> (f32, f32) {
        ((RULER.x + (point.x - self.area.min.x) * self.scale) as f32, (EDGE + (self.area.max.y - point.y) * self.scale) as f32)
    }

    fn path(&self, points: impl IntoIterator<Item = Point>, closed: bool) -> Option<Path> {
        let mut builder = PathBuilder::new();
        for (index, point) in points.into_iter().enumerate() {
            let (x, y) = self.at(point);
            if index == 0 { builder.move_to(x, y) } else { builder.line_to(x, y) }
        }
        if closed {
            builder.close();
        }
        // None for one of no size or beyond what single precision holds.
        builder.finish()
    }

    pub(crate) fn fill(&mut self, corners: impl IntoIterator<Item = Point>, colour: Colour) {
        if let Some(path) = self.path(corners, true) {
            self.pixels.fill_path(&path, &paint(colour, true), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// Triangles side by side, without smoothing their edges, which would show as seams.
    pub(crate) fn triangles(&mut self, corners: impl IntoIterator<Item = [Point; 3]>, colour: Colour) {
        let mut builder = PathBuilder::new();
        for triangle in corners {
            for (index, corner) in triangle.into_iter().enumerate() {
                let (x, y) = self.at(corner);
                if index == 0 { builder.move_to(x, y) } else { builder.line_to(x, y) }
            }
            builder.close();
        }
        if let Some(path) = builder.finish() {
            self.pixels.fill_path(&path, &paint(colour, false), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// Lines of one colour, `width` pixels wide, each from its start to its end.
    pub(crate) fn lines(&mut self, lines: impl IntoIterator<Item = (Point, Point)>, colour: Colour, width: f32) {
        let mut builder = PathBuilder::new();
        for (start, end) in lines {
            let ((x, y), (to_x, to_y)) = (self.at(start), self.at(end));
            builder.move_to(x, y);
            builder.line_to(to_x, to_y);
        }
        if let Some(path) = builder.finish() {
            self.stroke(&path, colour, width);
        }
    }

    pub(crate) fn outline(&mut self, corners: impl IntoIterator<Item = Point>, colour: Colour, width: f32) {
        if let Some(path) = self.path(corners, true) {
            self.stroke(&path, colour, width);
        }
    }

    pub(crate) fn circle(&mut self, centre: Point, radius: f64, colour: Colour, width: f32) {
        let (x, y) = self.at(centre);
        if let Some(path) = PathBuilder::from_circle(x, y, (radius * self.scale) as f32) {
            self.stroke(&path, colour, width);
        }
    }

    /// An arrow, its tip two short lines `tip` metres long as the canvas draws it.
    pub(crate) fn arrow(&mut self, start: Point, end: Point, tip: f64, colour: Colour, width: f32) {
        let (dx, dy) = (start.x - end.x, start.y - end.y);
        let length = dx.hypot(dy);
        let mut lines = vec![(start, end)];
        if length > 0.0 {
            // 45 degrees either way back from the end, never longer than the arrow.
            let reach = tip.min(length) / length * std::f64::consts::FRAC_1_SQRT_2;
            lines.push((end, Point { x: end.x + (dx - dy) * reach, y: end.y + (dx + dy) * reach }));
            lines.push((end, Point { x: end.x + (dx + dy) * reach, y: end.y + (dy - dx) * reach }));
        }
        self.lines(lines, colour, width);
    }

    fn stroke(&mut self, path: &Path, colour: Colour, width: f32) {
        self.pixels.stroke_path(path, &paint(colour, true), &Stroke { width, ..Stroke::default() }, Transform::identity(), None);
    }

    /// Writes `text` centred at the first of `places` where it covers no other text and stays in
    /// the image, and says whether there was one. Each place is on the floor, with how many of
    /// the text's heights lower its middle is.
    pub(crate) fn write(&mut self, text: &str, places: &[(Point, f32)], size: f32, colour: Colour) -> bool {
        let width = self.width(text, size);
        let (across, down) = ((self.pixels.width() as f64 - EDGE) as f32, self.pixels.height() as f32 - RULER.y as f32);
        for &(floor, lower) in places {
            let (x, y) = self.at(floor);
            let y = y + lower * size;
            let (left, top) = (x - width / 2.0, y - size * 0.6);
            let room = [left - 2.0, top, left + width + 2.0, top + size * 1.2];
            let inside = room[0] >= RULER.x as f32 && room[1] >= EDGE as f32 && room[2] <= across && room[3] <= down;
            if !inside || self.taken.iter().any(|other| room[0] < other[2] && other[0] < room[2] && room[1] < other[3] && other[1] < room[3]) {
                continue;
            }
            self.taken.push(room);
            // The ground behind it, so it reads over an object's edge or an arrow.
            if let Some(behind) = tiny_skia::Rect::from_ltrb(room[0], room[1], room[2], room[3]) {
                let [r, g, b] = CANVAS.map(|part| part as f32 / 255.0);
                self.pixels.fill_rect(behind, &paint([r, g, b, 0.55], true), Transform::identity(), None);
            }
            self.glyphs(text, left, y + size * 0.36, size, colour);
            return true;
        }
        false
    }

    /// How wide `text` is, in pixels.
    fn width(&self, text: &str, size: f32) -> f32 {
        let advance = |c: char| self.font.glyph_index(c).and_then(|glyph| self.font.glyph_hor_advance(glyph)).unwrap_or(0) as f32;
        text.chars().map(advance).sum::<f32>() * size / self.font.units_per_em() as f32
    }

    /// Writes `text` from `x`, its letters standing on `y`.
    fn glyphs(&mut self, text: &str, mut x: f32, y: f32, size: f32, colour: Colour) {
        let scale = size / self.font.units_per_em() as f32;
        let mut outline = Outline { builder: PathBuilder::new(), x, y, scale };
        for glyph in text.chars().map(|c| self.font.glyph_index(c).unwrap_or_default()) {
            outline.x = x;
            self.font.outline_glyph(glyph, &mut outline);
            x += self.font.glyph_hor_advance(glyph).unwrap_or(0) as f32 * scale;
        }
        if let Some(path) = outline.builder.finish() {
            self.pixels.fill_path(&path, &paint(colour, true), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// Where the ruler's lines are along one axis, at round metres, and with how many digits their
    /// numbers are written.
    fn round_metres(&self, from: f64, to: f64) -> (Vec<f64>, usize) {
        let step = round_step(RULER_STEP / self.scale);
        // No more than have room, also where a number is too large to count from.
        let lines = (0..=(LONGEST / RULER_STEP) as usize + 1).map(|line| ((from / step).ceil() + line as f64) * step + 0.0);
        (lines.take_while(|value| *value <= to).collect(), if step < 1.0 { (-step.log10()).ceil() as usize } else { 0 })
    }

    /// The ruler's faint lines at round metres along x and y, under everything.
    pub(crate) fn ruler_lines(&mut self) {
        let Rect { min, max } = self.area;
        for x in self.round_metres(min.x, max.x).0 {
            self.lines([(Point { x, y: min.y }, Point { x, y: max.y })], RULER_LINE, 1.0);
        }
        for y in self.round_metres(min.y, max.y).0 {
            self.lines([(Point { x: min.x, y }, Point { x: max.x, y })], RULER_LINE, 1.0);
        }
    }

    /// The ruler's numbers left and below, which an agent reads a position off, over whatever
    /// reaches out of the area.
    pub(crate) fn ruler(&mut self) {
        let Rect { min, max } = self.area;
        let (width, height) = (self.pixels.width() as f32, self.pixels.height() as f32);
        let (left, bottom, edge) = (RULER.x as f32, height - RULER.y as f32, EDGE as f32);
        let [r, g, b] = CANVAS.map(|part| part as f32 / 255.0);
        for (from_x, from_y, to_x, to_y) in [(0.0, 0.0, left, height), (0.0, bottom, width, height), (0.0, 0.0, width, edge), (width - edge, 0.0, width, height)] {
            if let Some(room) = tiny_skia::Rect::from_ltrb(from_x, from_y, to_x, to_y) {
                self.pixels.fill_rect(room, &paint([r, g, b, 1.0], false), Transform::identity(), None);
            }
        }
        let size = TEXT * 0.85;
        for (from, to, along_x) in [(min.x, max.x, true), (min.y, max.y, false)] {
            let (lines, digits) = self.round_metres(from, to);
            for (index, value) in lines.into_iter().enumerate() {
                let text = format!("{value:.digits$}{}", if index == 0 { " m" } else { "" });
                let long = self.width(&text, size);
                let (x, y) = self.at(if along_x { Point { x: value, y: from } } else { Point { x: from, y: value } });
                match along_x {
                    true => self.glyphs(&text, (x - long / 2.0).min(width - long - 1.0), bottom + size * 1.4, size, RULER_TEXT),
                    false => self.glyphs(&text, left - 6.0 - long, y + size * 0.36, size, RULER_TEXT),
                }
            }
        }
    }

    /// The image as a PNG.
    pub(crate) fn png(&self) -> Vec<u8> {
        let mut file = Vec::new();
        let (width, height) = self.size();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        // Nothing shows through the ground, so its fourth number says nothing.
        let colours: Vec<u8> = self.pixels.data().as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect();
        encoder.write_header().and_then(|mut writer| writer.write_image_data(&colours)).expect("an image in memory is written");
        file
    }
}

/// The colour names are written in.
pub(crate) fn name_colour() -> Colour {
    of_bytes(NAME)
}

/// A colour given as bytes, solid.
pub(crate) fn of_bytes(colour: [u8; 3]) -> Colour {
    let [r, g, b] = colour.map(|part| part as f32 / 255.0);
    [r, g, b, 1.0]
}

fn paint(colour: Colour, smooth: bool) -> Paint<'static> {
    let [r, g, b, a] = colour.map(|part| part.clamp(0.0, 1.0));
    Paint { shader: Shader::SolidColor(Color::from_rgba(r, g, b, a).expect("each part is from 0 to 1")), anti_alias: smooth, ..Paint::default() }
}

/// The least of 1, 2, 5, 10, 20 and so on that is at least `least`.
fn round_step(least: f64) -> f64 {
    let power = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|times| times * power).find(|step| *step >= least).unwrap_or(least)
}

/// A letter's outline on its way into a path, from the font's units with y upwards.
struct Outline {
    builder: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}

impl Outline {
    fn to(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.to(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.to(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.to(x1, y1), self.to(x, y));
        self.builder.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.to(x1, y1), self.to(x2, y2), self.to(x, y));
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}
