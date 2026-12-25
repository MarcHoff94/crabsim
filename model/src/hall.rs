//! A layout's hall (ADR 0046, spec issue 416, PR L4): its outline, pillars, areas kept clear and
//! the distance to keep, and what of a model doesn't fit in it, which is a warning and never
//! stops a run.
//!
//! An object is compared with the hall in the layout's own coordinates, where pillars lie along
//! the axes, so of a grid only the pillars around it are looked at: checking the one object a
//! change moved costs the same in a hall of any size.

use crate::footprint::{LEAST_AREA, Piece, between, bounds, corners, cross, edges, in_layout, shared, signed_area};
use crate::layout::{LayoutUse, Point};
use crate::read::Broken;
use crate::{Model, Problem};
use std::collections::BTreeMap;

/// The most pillars a hall can have, and the most corners an outline or area.
const MOST_PILLARS: usize = 10_000;
const MOST_CORNERS: usize = 1_000;
/// The least distance in metres that counts, so that nothing placed exactly at a pillar or at the
/// distance to keep warns through rounding.
const LEAST: f64 = 0.001;

/// What crabsim checks a model against. Everything in it is optional: a hall of which only the
/// pillars are known has only those. Lengths are in metres, in the layout's own coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hall {
    /// The inside of its walls, corner by corner, either way round. Empty when it isn't known.
    pub outline: Vec<Point>,
    /// How high the walls are, for a view. Nothing is checked against it.
    pub wall_height: Option<f64>,
    pub pillars: Vec<Pillars>,
    pub keep_clear: Vec<KeepClear>,
    /// The distance objects keep from the walls and the pillars.
    pub clearance: f64,
}

/// Pillars of one size: one of them, or a grid. Their sides lie along the layout's axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pillars {
    /// How thick a pillar is along x and y.
    pub size: Point,
    pub place: PillarPlace,
    /// How high they are, or `None` up to the roof.
    pub height: Option<f64>,
}

/// Where the middle of each pillar is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PillarPlace {
    At(Point),
    /// One `every` so far along x and y, the first at `from` and none further than `to`.
    Grid { every: Point, from: Point, to: Point },
}

/// An area where no object may stand, such as an aisle.
#[derive(Debug, Clone, PartialEq)]
pub struct KeepClear {
    pub name: String,
    /// Its corners, either way round.
    pub area: Vec<Point>,
    /// How far up it is kept clear, or `None` all the way.
    pub up_to: Option<f64>,
}

/// One thing of the hall an object doesn't fit with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Misfit {
    /// The object's place in the model's instances.
    pub instance: usize,
    pub part: HallPart,
    pub by: HowFar,
    /// Where, in the model's coordinates: a pillar's middle, or else a point where they meet.
    pub at: Point,
}

/// What of the hall it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HallPart {
    /// The outline: the object is outside it, or too close to it.
    Walls,
    /// A pillar, the worst of those it is in or too close to, `more` being the others.
    Pillar { more: usize },
    /// The area at this place in [`Hall::keep_clear`].
    Area(usize),
}

/// How far an object is where it shouldn't be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HowFar {
    /// So many metres too far: into a pillar or an area, or out of the hall.
    Into(f64),
    /// Across it from one side to the other, over so many square metres.
    Across(f64),
    /// Not in it, but only so many metres away, closer than the hall's clearance.
    Near(f64),
}

impl Pillars {
    /// How many there are along x and along y.
    pub fn counts(&self) -> (usize, usize) {
        match self.place {
            PillarPlace::At(_) => (1, 1),
            PillarPlace::Grid { every, from, to } => (count(every.x, from.x, to.x), count(every.y, from.y, to.y)),
        }
    }

    /// The middle of the pillar this many along x and y from the first.
    fn middle(&self, (along_x, along_y): (usize, usize)) -> Point {
        match self.place {
            PillarPlace::At(at) => at,
            PillarPlace::Grid { every, from, .. } => Point { x: from.x + every.x * along_x as f64, y: from.y + every.y * along_y as f64 },
        }
    }

    /// The middle of every pillar, in the layout.
    pub fn middles(&self) -> impl Iterator<Item = Point> + '_ {
        let (columns, rows) = self.counts();
        (0..rows).flat_map(move |row| (0..columns).map(move |column| self.middle((column, row)))).take(MOST_PILLARS)
    }

    /// Whether the rectangle around all of them reaches into the one from `low` to `high`.
    fn reach_into(&self, low: Point, high: Point) -> bool {
        let (first, last) = match self.place {
            PillarPlace::At(at) => (at, at),
            PillarPlace::Grid { from, to, .. } => (from, to),
        };
        let half = Point { x: self.size.x / 2.0, y: self.size.y / 2.0 };
        first.x - half.x <= high.x && last.x + half.x >= low.x && first.y - half.y <= high.y && last.y + half.y >= low.y
    }

    /// Those that reach into the rectangle from `low` to `high`, by how many along x and y they
    /// are from the first.
    fn around(&self, low: Point, high: Point) -> impl Iterator<Item = (usize, usize)> + use<> {
        let (columns, rows) = self.counts();
        let first = self.middle((0, 0));
        let every = match self.place {
            PillarPlace::At(_) => Point::default(),
            PillarPlace::Grid { every, .. } => every,
        };
        let span = |count: usize, first: f64, every: f64, half: f64, low: f64, high: f64| {
            let (low, high) = (low - half - first, high + half - first);
            if count == 1 {
                return if low <= 0.0 && 0.0 <= high { 0..1 } else { 0..0 };
            }
            // A number below 0 or beyond every whole one becomes the nearest there is.
            (low / every).ceil() as usize..if high < 0.0 { 0 } else { ((high / every) as usize + 1).min(count) }
        };
        let along_x = span(columns, first.x, every.x, self.size.x / 2.0, low.x, high.x);
        let along_y = span(rows, first.y, every.y, self.size.y / 2.0, low.y, high.y);
        along_y.flat_map(move |row| along_x.clone().map(move |column| (column, row)))
    }

    /// The four corners of the pillar whose middle is `at`, counterclockwise.
    fn corners(&self, at: Point) -> [Point; 4] {
        let (x, y) = (self.size.x / 2.0, self.size.y / 2.0);
        [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| Point { x: at.x + x, y: at.y + y })
    }
}

/// How many pillars stand `every` so far from `from` to `to`.
fn count(every: f64, from: f64, to: f64) -> usize {
    // The last still counts where rounding puts it just beyond `to`.
    let steps = (to - from) / every + 1e-6;
    if every > 0.0 && steps >= 1.0 { (steps as usize).saturating_add(1) } else { 1 }
}

impl Hall {
    /// Whether nothing is known of it, so that nothing can be out of place in it.
    pub fn is_empty(&self) -> bool {
        self.outline.is_empty() && self.pillars.is_empty() && self.keep_clear.is_empty() && self.wall_height.is_none() && self.clearance == 0.0
    }

    /// Every problem in the hall, but for what couldn't be read.
    pub(crate) fn problems(&self, broken: &Broken, problem: &mut impl FnMut(String, &str, String)) {
        let unread = |pointer: &str| broken.hall.contains(pointer);
        let above_zero = |length: Option<f64>| length.is_none_or(|length| length > 0.0);
        if !self.outline.is_empty() {
            polygon_problem(&self.outline).into_iter().for_each(|message| problem("/hall/outline".into(), "", format!("the hall's outline {message}")));
        }
        if !above_zero(self.wall_height) {
            problem("/hall/wall_height".into(), "", "the walls' height should be above 0".into());
        }
        if self.clearance.is_nan() || self.clearance < 0.0 {
            problem("/hall/clearance".into(), "", "the distance to keep can't be below 0".into());
        }
        let mut pillars_before = 0;
        for (index, pillars) in self.pillars.iter().enumerate() {
            let pointer = format!("/hall/pillars/{index}");
            if unread(&pointer) {
                continue;
            }
            if !(pillars.size.x > 0.0 && pillars.size.y > 0.0) {
                problem(format!("{pointer}/size"), "", "a pillar's size should be above 0 both ways, such as [0.5, 0.5]".into());
            }
            if !above_zero(pillars.height) {
                problem(format!("{pointer}/height"), "", "a pillar's height should be above 0: leave it out for one up to the roof".into());
            }
            if let PillarPlace::Grid { every, from, to } = pillars.place {
                if !(from.x <= to.x && from.y <= to.y) {
                    problem(format!("{pointer}/to"), "", "a grid's `to` lies beyond its `from`: `from` is the pillar with the smallest x and y, `to` the one with the largest".into());
                    continue;
                }
                // Along an axis with a single row, the distance to the next says nothing.
                if !(every.x > 0.0 || from.x == to.x) || !(every.y > 0.0 || from.y == to.y) {
                    problem(format!("{pointer}/every"), "", "the distance from pillar to pillar should be above 0, such as [12, 12]".into());
                    continue;
                }
            }
            let (columns, rows) = pillars.counts();
            let here = columns.saturating_mul(rows);
            if here.saturating_add(pillars_before) > MOST_PILLARS {
                problem(pointer, "", format!("these are {here} pillars, and a hall can have {MOST_PILLARS} at most: check `every`, in metres"));
            }
            pillars_before = here.saturating_add(pillars_before);
        }
        for (index, area) in self.keep_clear.iter().enumerate() {
            let pointer = format!("/hall/keep_clear/{index}");
            if !unread(&format!("{pointer}/name")) {
                if area.name.trim().is_empty() {
                    problem(format!("{pointer}/name"), "", "an area kept clear needs a name, such as \"Aisle\"".into());
                } else if self.keep_clear[..index].iter().any(|other| other.name == area.name) {
                    problem(format!("{pointer}/name"), &area.name, format!("another area is called `{}` already", area.name));
                }
            }
            if !unread(&format!("{pointer}/area")) {
                polygon_problem(&area.area).into_iter().for_each(|message| problem(format!("{pointer}/area"), &area.name, format!("the area {message}")));
            }
            if !above_zero(area.up_to) {
                problem(format!("{pointer}/up_to"), &area.name, "how far up an area is kept clear should be above 0: leave it out for all the way".into());
            }
        }
    }

    /// What is probably a mistake in the hall: pillars outside its outline.
    pub(crate) fn warnings(&self) -> Vec<Problem> {
        if self.outline.is_empty() {
            return Vec::new();
        }
        let outside = |at: &Point| !contains(&self.outline, *at) && nearest(&self.outline, *at).0 > LEAST;
        let warning = |(index, pillars): (usize, &Pillars)| {
            let first = pillars.middles().find(outside)?;
            let message = match pillars.middles().filter(outside).count() {
                1 => format!("the pillar at {} is outside the hall's outline", place(first)),
                count => format!("{count} of these pillars are outside the hall's outline, such as the one at {}", place(first)),
            };
            Some(Problem { pointer: format!("/hall/pillars/{index}"), name: None, message })
        };
        self.pillars.iter().enumerate().filter_map(warning).collect()
    }

    /// How an object, as its pieces' corners in the layout, stands to the outline, and where.
    fn against_walls(&self, object: &[[Point; 4]]) -> Option<(HowFar, Point)> {
        if self.outline.is_empty() {
            return None;
        }
        let mut deepest: Option<(f64, Point)> = None;
        let mut across: Option<(f64, Point)> = None;
        let mut near = (f64::INFINITY, Point::default());
        for piece in object {
            let outside = signed_area(piece).abs() - shared(&self.outline, piece).map_or(0.0, |(_, area)| area);
            if outside > LEAST_AREA {
                let middle = Point { x: (piece[0].x + piece[2].x) / 2.0, y: (piece[0].y + piece[2].y) / 2.0 };
                across = Some((across.map_or(0.0, |(area, _)| area) + outside, middle));
                for &corner in piece.iter().filter(|corner| !contains(&self.outline, **corner)) {
                    let out = nearest(&self.outline, corner).0;
                    if out > LEAST && deepest.is_none_or(|(most, _)| out > most) {
                        deepest = Some((out, corner));
                    }
                }
            } else if self.clearance > 0.0 {
                let gap = apart(piece, &self.outline);
                if gap.0 < near.0 {
                    near = gap;
                }
            }
        }
        let far = deepest.map(|(metres, at)| (HowFar::Into(metres), at)).or(across.map(|(area, at)| (HowFar::Across(area), at)));
        far.or_else(|| (near.0 < self.clearance - LEAST).then_some((HowFar::Near(near.0), near.1)))
    }

    /// How an object stands to the pillars: the worst of them, where it is, and how many more it
    /// is in or too close to.
    fn against_pillars(&self, pieces: &[Piece]) -> Option<(HowFar, Point, usize)> {
        // By pillar, how far apart they are, below 0 for how deep the object is in it.
        let mut gaps: BTreeMap<(usize, usize, usize), f64> = BTreeMap::new();
        // Most are nowhere near the object, which with thousands of single pillars has to be found
        // out quickly for each.
        let (low, high) = bounds(&pieces.iter().flat_map(|&piece| corners(piece)).collect::<Vec<_>>());
        let (low, high) = (Point { x: low.x - self.clearance, y: low.y - self.clearance }, Point { x: high.x + self.clearance, y: high.y + self.clearance });
        for (index, pillars) in self.pillars.iter().enumerate().filter(|(_, pillars)| pillars.reach_into(low, high)) {
            for piece in pieces.iter().filter_map(|&piece| between(piece, f64::NEG_INFINITY, pillars.height.unwrap_or(f64::INFINITY) - LEAST)) {
                let piece = corners(piece);
                let (low, high) = bounds(&piece);
                let keep = self.clearance;
                for (column, row) in pillars.around(Point { x: low.x - keep, y: low.y - keep }, Point { x: high.x + keep, y: high.y + keep }) {
                    let gap = gap(&piece, &pillars.corners(pillars.middle((column, row))));
                    if gap < -LEAST || gap < self.clearance - LEAST {
                        let least = gaps.entry((index, column, row)).or_insert(gap);
                        *least = least.min(gap);
                    }
                }
            }
        }
        let (&(index, column, row), &gap) = gaps.iter().min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        let by = if gap < -LEAST { HowFar::Into(-gap) } else { HowFar::Near(gap.max(0.0)) };
        Some((by, self.pillars[index].middle((column, row)), gaps.len() - 1))
    }
}

impl KeepClear {
    /// How far an object that stands `height` tall is in the area, and where.
    fn against(&self, pieces: &[Piece], height: f64) -> Option<(HowFar, Point)> {
        let mut deepest: Option<(f64, Point)> = None;
        let mut across: Option<(f64, Point)> = None;
        // What passes under the floor or over the area is out of its way.
        for piece in pieces.iter().filter_map(|&piece| between(piece, LEAST - height, self.up_to.unwrap_or(f64::INFINITY) - LEAST)) {
            let piece = corners(piece);
            let Some((at, area)) = shared(&self.area, &piece) else { continue };
            across = Some((across.map_or(0.0, |(area, _)| area) + area, at));
            for &corner in piece.iter().filter(|corner| contains(&self.area, **corner)) {
                let into = nearest(&self.area, corner).0;
                if into > LEAST && deepest.is_none_or(|(most, _)| into > most) {
                    deepest = Some((into, corner));
                }
            }
        }
        deepest.map(|(metres, at)| (HowFar::Into(metres), at)).or(across.map(|(area, at)| (HowFar::Across(area), at)))
    }
}

impl Model {
    /// What of `hall`, the hall of the layout the model stands in as `stands` says, the object at
    /// `index` doesn't fit with: at most one entry for the walls, one for the pillars and one for
    /// each area. None for an object without a position. For a model and a layout without
    /// problems.
    pub fn misfits_of(&self, index: usize, stands: &LayoutUse, hall: &Hall) -> Vec<Misfit> {
        let Some(shape) = self.shape(index) else { return Vec::new() };
        let pieces: Vec<Piece> = shape.pieces.iter().map(|&piece| in_layout(piece, stands)).collect();
        let misfit = |part: HallPart, by: HowFar, at: Point| Misfit { instance: index, part, by, at: stands.in_model(at) };
        let mut misfits = Vec::new();
        let object: Vec<[Point; 4]> = pieces.iter().map(|&piece| corners(piece)).collect();
        misfits.extend(hall.against_walls(&object).map(|(by, at)| misfit(HallPart::Walls, by, at)));
        misfits.extend(hall.against_pillars(&pieces).map(|(by, at, more)| misfit(HallPart::Pillar { more }, by, at)));
        for (area, kept) in hall.keep_clear.iter().enumerate() {
            misfits.extend(kept.against(&pieces, shape.height).map(|(by, at)| misfit(HallPart::Area(area), by, at)));
        }
        misfits
    }

    /// The same for every object of the model, in file order.
    pub fn misfits(&self, stands: &LayoutUse, hall: &Hall) -> Vec<Misfit> {
        if hall.is_empty() {
            return Vec::new();
        }
        (0..self.instances.len()).flat_map(|index| self.misfits_of(index, stands, hall)).collect()
    }

    /// A misfit as a warning, on its object, as [`Model::layout_warnings`] gives it: one that
    /// `misfits` or `misfits_of` found with this model and this hall.
    pub fn misfit_warning(&self, misfit: &Misfit, stands: &LayoutUse, hall: &Hall) -> Problem {
        let layout = &stands.name;
        let at = place(misfit.at);
        let kept = hall.clearance;
        let message = match (misfit.part, misfit.by) {
            (HallPart::Walls, HowFar::Into(metres)) => format!("it reaches {} m out of the hall of `{layout}` at {at}: move it", hundredths(metres)),
            (HallPart::Walls, HowFar::Across(area)) => format!("{} m² of it lie outside the hall of `{layout}`, around {at}: move it", hundredths(area)),
            (HallPart::Walls, HowFar::Near(metres)) => {
                format!("it is {} m from the hall's wall at {at}, and `{layout}` keeps {kept} m clear along it: move it", hundredths(metres))
            }
            (HallPart::Pillar { more }, by) => {
                let others = match more {
                    0 => String::new(),
                    1 => ", and one more pillar is in its way".into(),
                    more => format!(", and {more} more pillars are in its way"),
                };
                match by {
                    HowFar::Near(metres) => format!("it is {} m from the pillar of `{layout}` at {at}, which keeps {kept} m clear around it{others}: move it", hundredths(metres)),
                    HowFar::Into(by) | HowFar::Across(by) => format!("it stands {} m into the pillar of `{layout}` at {at}{others}: move it", hundredths(by)),
                }
            }
            (HallPart::Area(area), by) => {
                let KeepClear { name, up_to, .. } = &hall.keep_clear[area];
                let over = up_to.map_or(String::new(), |up_to| format!(", or take it over at {up_to} m or higher"));
                match by {
                    HowFar::Across(area) => format!("it crosses `{name}`, which `{layout}` keeps clear, and takes {} m² of it around {at}: move it{over}", hundredths(area)),
                    HowFar::Into(metres) | HowFar::Near(metres) => format!("it stands {} m into `{name}` at {at}, which `{layout}` keeps clear: move it{over}", hundredths(metres)),
                }
            }
        };
        Problem { pointer: format!("/instances/{}", misfit.instance), name: Some(self.instances[misfit.instance].name.clone()), message }
    }
}

/// A place as a warning says it, to the centimetre.
fn place(at: Point) -> String {
    let written = |value: f64| {
        let rounded = (value * 100.0).round() / 100.0;
        // Never `-0`.
        if rounded == 0.0 { 0.0 } else { rounded }
    };
    format!("({}, {}) m", written(at.x), written(at.y))
}

/// A distance or an area as a warning says it: to the hundredth, and never as nothing.
fn hundredths(value: f64) -> String {
    if value < 0.005 { "less than 0.01".into() } else { format!("{value:.2}") }
}

/// What keeps these corners from being an area.
fn polygon_problem(corners: &[Point]) -> Option<String> {
    if corners.len() < 3 {
        return Some(format!("has {} corners, and it takes three or more, such as [[0, 0], [72, 0], [72, 48], [0, 48]]", corners.len()));
    }
    if corners.len() > MOST_CORNERS {
        return Some(format!("has {} corners, and can have {MOST_CORNERS} at most: leave out what no object can meet", corners.len()));
    }
    let edges: Vec<(Point, Point)> = edges(corners).collect();
    let crossing = |a: (Point, Point), b: (Point, Point)| {
        let sides = |edge: (Point, Point), other: (Point, Point)| cross(edge.0, edge.1, other.0) * cross(edge.0, edge.1, other.1) < 0.0;
        sides(a, b) && sides(b, a)
    };
    for (i, &a) in edges.iter().enumerate() {
        if let Some(j) = (i + 1..edges.len()).find(|&j| crossing(a, edges[j])) {
            let corner = |index: usize| place(corners[index % corners.len()]);
            return Some(format!(
                "crosses itself: the side from {} to {} and the one from {} to {}. List the corners in order, going round once",
                corner(i),
                corner(i + 1),
                corner(j),
                corner(j + 1)
            ));
        }
    }
    let area = signed_area(corners).abs();
    (area.is_nan() || area <= LEAST_AREA).then(|| "takes no floor: its corners lie on one line".into())
}

/// Whether `point` lies in the polygon, whichever way it turns.
fn contains(polygon: &[Point], point: Point) -> bool {
    let crossed = edges(polygon).filter(|(a, b)| (a.y > point.y) != (b.y > point.y) && point.x < a.x + (point.y - a.y) / (b.y - a.y) * (b.x - a.x));
    crossed.count() % 2 == 1
}

/// How far `point` is from the polygon's sides, and the nearest point on them.
fn nearest(polygon: &[Point], point: Point) -> (f64, Point) {
    let mut least = (f64::INFINITY, point);
    for (a, b) in edges(polygon) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let squared = dx * dx + dy * dy;
        let share = if squared > 0.0 { (((point.x - a.x) * dx + (point.y - a.y) * dy) / squared).clamp(0.0, 1.0) } else { 0.0 };
        let on = Point { x: a.x + dx * share, y: a.y + dy * share };
        let distance = (point.x - on.x).hypot(point.y - on.y);
        if distance < least.0 {
            least = (distance, on);
        }
    }
    least
}

/// How far the sides of two polygons are apart where they don't cross, and the nearest point on
/// `b`'s.
fn apart(a: &[Point], b: &[Point]) -> (f64, Point) {
    let from_a = a.iter().map(|&corner| nearest(b, corner));
    let from_b = b.iter().map(|&corner| (nearest(a, corner).0, corner));
    from_a.chain(from_b).min_by(|x, y| x.0.total_cmp(&y.0)).unwrap_or((f64::INFINITY, Point::default()))
}

/// How far two convex, counterclockwise quadrilaterals are apart, below 0 for how far one has to
/// move until they aren't in each other.
fn gap(a: &[Point; 4], b: &[Point; 4]) -> f64 {
    let beyond = |of: &[Point; 4], other: &[Point; 4]| {
        edges(of)
            .filter_map(|(from, to)| {
                let length = (to.x - from.x).hypot(to.y - from.y);
                (length > 0.0).then(|| other.iter().map(|&corner| -cross(from, to, corner) / length).fold(f64::INFINITY, f64::min))
            })
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let most = beyond(a, b).max(beyond(b, a));
    if most <= 0.0 { most } else { apart(a, b).0 }
}
