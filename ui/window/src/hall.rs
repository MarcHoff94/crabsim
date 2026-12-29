//! A layout's hall in the window (ADR 0046, spec issue 416, L6): what the Layout panel sets of it
//! and says about it, what a press on the canvas takes hold of, which objects don't fit in it
//! while they or it are dragged, and what the canvas needs to fill an area. Plain Rust with no
//! egui or Bevy types.

use crate::layouts::Layouts;
use crate::view::{ObjectView, Point, Rect};
use crabsim::ModelDescription;
use crabsim_model::hall::{KeepClear, PillarPlace, Pillars};
use crabsim_model::layout::Point as PlanPoint;
use crabsim_model::{Hall, Layout, LayoutUse, Misfit, Model};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The most pillars a hall can have, as the layout file's reader has it.
pub const MOST_PILLARS: usize = 10_000;

/// How finely a drag on the canvas places something, in metres: a pixel is rarely less.
const STEP: f64 = 0.01;

/// An entry of the hall's lists, which the panel shows and the canvas drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    /// Of `Hall::pillars`: one of them, or a grid, which moves as one.
    Pillars(usize),
    /// Of `Hall::keep_clear`.
    Area(usize),
}

/// What was taken hold of on the canvas, as it was then.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub item: Item,
    /// Where it was pressed, in the layout.
    from: PlanPoint,
    start: Hall,
}

/// Pillars being added: 0 is what isn't given yet.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NewPillars {
    pub size: [f64; 2],
    pub every: [f64; 2],
}

/// The smallest rectangle around these points.
pub fn around(points: impl IntoIterator<Item = PlanPoint>) -> Option<Rect> {
    points.into_iter().fold(None, |around: Option<Rect>, at| {
        let at = Point { x: at.x, y: at.y };
        let Some(Rect { min, max }) = around else { return Some(Rect { min: at, max: at }) };
        Some(Rect { min: Point { x: min.x.min(at.x), y: min.y.min(at.y) }, max: Point { x: max.x.max(at.x), y: max.y.max(at.y) } })
    })
}

/// These corners as a rectangle along the layout's axes, if that is what they are.
pub fn rectangle(corners: &[PlanPoint]) -> Option<Rect> {
    let rect = around(corners.iter().copied())?;
    let on = |at: f64, low: f64, high: f64| at == low || at == high;
    let turns = (0..4).all(|k| {
        let (Some(a), Some(b)) = (corners.get(k), corners.get((k + 1) % 4)) else { return false };
        (a.x == b.x) != (a.y == b.y)
    });
    (corners.len() == 4 && turns && corners.iter().all(|at| on(at.x, rect.min.x, rect.max.x) && on(at.y, rect.min.y, rect.max.y))).then_some(rect)
}

/// The corners of a rectangle, counterclockwise from its lower left.
pub fn corners_of(rect: Rect) -> Vec<PlanPoint> {
    let Rect { min, max } = rect;
    [(min.x, min.y), (max.x, min.y), (max.x, max.y), (min.x, max.y)].map(|(x, y)| PlanPoint { x: rounded(x), y: rounded(y) }).to_vec()
}

/// To the thousandth, as readable in the file.
fn rounded(number: f64) -> f64 {
    (number * 1000.0).round() / 1000.0 + 0.0
}

/// A length as the panel says it, without digits it doesn't need.
fn length(metres: f64) -> f64 {
    (metres * 100.0).round() / 100.0
}

pub(crate) fn size(width: f64, depth: f64) -> String {
    format!("{} \u{d7} {}", length(width), length(depth))
}

/// The hall in a few words, such as `72 × 48 m, 15 pillars, 1 area kept clear`, none when nothing
/// is known of it.
pub fn summary(hall: &Hall) -> Option<String> {
    let mut words = Vec::new();
    if let Some(rect) = around(hall.outline.iter().copied()) {
        words.push(format!("{} m", size(rect.max.x - rect.min.x, rect.max.y - rect.min.y)));
    }
    let many = |count: usize, one: &str, more: &str| if count == 1 { format!("1 {one}") } else { format!("{count} {more}") };
    let pillars: usize = hall.pillars.iter().map(count).sum();
    if pillars > 0 {
        words.push(many(pillars, "pillar", "pillars"));
    }
    if !hall.keep_clear.is_empty() {
        words.push(many(hall.keep_clear.len(), "area kept clear", "areas kept clear"));
    }
    (!words.is_empty()).then(|| words.join(", "))
}

/// How many pillars an entry stands for.
pub fn count(pillars: &Pillars) -> usize {
    let (columns, rows) = pillars.counts();
    columns.saturating_mul(rows)
}

/// Where pillars stand: a single one's middle, or a grid's first.
pub fn first(pillars: &Pillars) -> PlanPoint {
    match pillars.place {
        PillarPlace::At(at) => at,
        PillarPlace::Grid { from, .. } => from,
    }
}

/// The entries in the panel's order: pillars, then areas.
pub fn items(hall: &Hall) -> usize {
    hall.pillars.len() + hall.keep_clear.len()
}

/// The entry at this place in the panel's list.
pub fn item_at(hall: &Hall, place: usize) -> Item {
    if place < hall.pillars.len() { Item::Pillars(place) } else { Item::Area(place - hall.pillars.len()) }
}

pub fn place_of(hall: &Hall, item: Item) -> usize {
    match item {
        Item::Pillars(index) => index,
        Item::Area(index) => hall.pillars.len() + index,
    }
}

/// Whether the hall still has it.
pub fn has(hall: &Hall, item: Item) -> bool {
    match item {
        Item::Pillars(index) => index < hall.pillars.len(),
        Item::Area(index) => index < hall.keep_clear.len(),
    }
}

/// An entry in a few words, such as `15 pillars every 12 × 12 m`.
pub fn words(hall: &Hall, item: Item) -> String {
    match item {
        Item::Pillars(index) => {
            let pillars = &hall.pillars[index];
            match pillars.place {
                PillarPlace::At(at) => format!("Pillar at {}, {}", length(at.x), length(at.y)),
                PillarPlace::Grid { every, .. } => match count(pillars) {
                    1 => format!("1 pillar, {} m", size(pillars.size.x, pillars.size.y)),
                    count => format!("{count} pillars every {} m", size(every.x, every.y)),
                },
            }
        }
        Item::Area(index) => {
            let area = &hall.keep_clear[index];
            let across = around(area.area.iter().copied()).map(|rect| size(rect.max.x - rect.min.x, rect.max.y - rect.min.y));
            format!("{}, {} m", area.name, across.unwrap_or_default())
        }
    }
}

/// Takes an entry out of the hall.
pub fn remove(hall: &mut Hall, item: Item) {
    if has(hall, item) {
        match item {
            Item::Pillars(index) => drop(hall.pillars.remove(index)),
            Item::Area(index) => drop(hall.keep_clear.remove(index)),
        }
    }
}

/// Moves an entry by so many metres in the layout.
pub fn shift(hall: &mut Hall, item: Item, by: PlanPoint) {
    let shifted = |at: PlanPoint| PlanPoint { x: rounded(at.x + by.x), y: rounded(at.y + by.y) };
    match item {
        Item::Pillars(index) => {
            let Some(pillars) = hall.pillars.get_mut(index) else { return };
            pillars.place = match pillars.place {
                PillarPlace::At(at) => PillarPlace::At(shifted(at)),
                PillarPlace::Grid { every, from, to } => PillarPlace::Grid { every, from: shifted(from), to: shifted(to) },
            };
        }
        Item::Area(index) => {
            let Some(area) = hall.keep_clear.get_mut(index) else { return };
            area.area.iter_mut().for_each(|corner| *corner = shifted(*corner));
        }
    }
}

/// The place an entry is told by: a pillar's or a grid's first middle, or an area's lower left.
pub fn place(hall: &Hall, item: Item) -> Option<PlanPoint> {
    match item {
        Item::Pillars(index) => hall.pillars.get(index).map(first),
        Item::Area(index) => around(hall.keep_clear.get(index)?.area.iter().copied()).map(|rect| PlanPoint { x: rect.min.x, y: rect.min.y }),
    }
}

/// The grid that starts at `from` with so many pillars along x and y.
pub fn grid(every: PlanPoint, from: PlanPoint, numbers: (usize, usize)) -> PillarPlace {
    let to = |from: f64, every: f64, number: usize| rounded(from + every * number.saturating_sub(1) as f64);
    PillarPlace::Grid { every, from, to: PlanPoint { x: to(from.x, every.x, numbers.0), y: to(from.y, every.y, numbers.1) } }
}

impl NewPillars {
    /// The pillars this makes: a grid filling `room`, from one distance inside its lower left to
    /// the last that is still inside, or a single one at `middle` when no distance is given. Why
    /// not, when it can't be.
    pub fn made(&self, room: Rect, middle: PlanPoint) -> Result<Pillars, &'static str> {
        if !self.size.iter().all(|&side| side > 0.0) {
            return Err("Give a pillar's size first.");
        }
        let size = PlanPoint { x: self.size[0], y: self.size[1] };
        let [x, y] = self.every;
        if x <= 0.0 && y <= 0.0 {
            return Ok(Pillars { size, place: PillarPlace::At(PlanPoint { x: rounded(middle.x), y: rounded(middle.y) }), height: None });
        }
        if x <= 0.0 || y <= 0.0 {
            return Err("Give the distance both ways, or neither for a single pillar.");
        }
        if x < size.x || y < size.y {
            return Err("They would stand in each other: the distance is from middle to middle.");
        }
        // A pillar on the far wall isn't one inside the hall, and where not even one distance fits
        // there is one row in the middle.
        let along = |low: f64, high: f64, every: f64| match ((high - low) / every - 1e-6).floor() {
            number if number >= 1.0 => (rounded(low + every), number),
            _ => (rounded((low + high) / 2.0), 1.0),
        };
        let ((from_x, columns), (from_y, rows)) = (along(room.min.x, room.max.x, x), along(room.min.y, room.max.y, y));
        if columns * rows > MOST_PILLARS as f64 {
            return Err("These would be more than 10,000 pillars. Check the distance, in metres.");
        }
        let from = PlanPoint { x: from_x, y: from_y };
        Ok(Pillars { size, place: grid(PlanPoint { x, y }, from, (columns as usize, rows as usize)), height: None })
    }
}

/// A name for a new area that none has yet.
pub fn free_area_name(hall: &Hall) -> String {
    (1..).map(|number| format!("Area {number}")).find(|name| !hall.keep_clear.iter().any(|area| area.name == *name)).expect("some number is free")
}

/// What keeps `name` from being the area's at `index`.
pub fn area_name_problem(hall: &Hall, index: usize, name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return Some("An area needs a name, such as Aisle.".to_string());
    }
    let taken = hall.keep_clear.iter().enumerate().any(|(other, area)| other != index && area.name == name.trim());
    taken.then(|| format!("Another area is called {} already.", name.trim()))
}

/// A new area of 10 by 4 m around `middle`, smaller where the hall is.
pub fn new_area(hall: &Hall, middle: PlanPoint) -> KeepClear {
    let room = around(hall.outline.iter().copied());
    let (width, depth) = room.map_or((10.0, 4.0), |room| ((room.max.x - room.min.x).min(10.0), (room.max.y - room.min.y).min(4.0)));
    let low = PlanPoint { x: length(middle.x - width / 2.0), y: length(middle.y - depth / 2.0) };
    let area = corners_of(Rect { min: Point { x: low.x, y: low.y }, max: Point { x: low.x + width, y: low.y + depth } });
    KeepClear { name: free_area_name(hall), area, up_to: None }
}

/// The parts of the hall that differ from `asked`, as `set_layout` takes them: each whole, and
/// `[]` or 0 for one taken away.
pub fn changes(shown: &Hall, asked: &Hall) -> Map<String, Value> {
    let mut changes = Map::new();
    if shown == asked {
        return changes;
    }
    // As the layout file writes it.
    let written = Layout { hall: Hall { pillars: Vec::new(), ..shown.clone() }, ..Layout::default() }.save();
    let mut file: Value = serde_json::from_str(&written).unwrap_or_default();
    let mut part = |name: &str, differs: bool, none: Value| {
        if differs {
            changes.insert(name.to_string(), file["hall"].get_mut(name).map_or(none, Value::take));
        }
    };
    part("outline", shown.outline != asked.outline, json!([]));
    part("wall_height", shown.wall_height != asked.wall_height, json!(0));
    part("keep_clear", shown.keep_clear != asked.keep_clear, json!([]));
    part("clearance", shown.clearance != asked.clearance, json!(0));
    if shown.pillars != asked.pillars {
        changes.insert("pillars".to_string(), shown.pillars.iter().map(pillars_written).collect());
    }
    changes
}

/// Pillars as `set_layout` takes them. By hand rather than through the file's own form, which for
/// thousands of single pillars, as a drawing gives them, would hold up the frame.
fn pillars_written(pillars: &Pillars) -> Value {
    let point = |at: PlanPoint| json!([at.x, at.y]);
    let mut written = json!({ "size": point(pillars.size) });
    match pillars.place {
        PillarPlace::At(at) => written["at"] = point(at),
        PillarPlace::Grid { every, from, to } => {
            written["every"] = point(every);
            written["from"] = point(from);
            written["to"] = point(to);
        }
    }
    if let Some(height) = pillars.height {
        written["height"] = json!(height);
    }
    written
}

// ---------- On the canvas ----------

/// The entry at a point of the layout, a pillar before an area, as they are drawn, and of areas in
/// each other the smallest. `within` is how far beside a pillar still counts.
pub fn item_under(hall: &Hall, at: PlanPoint, within: f64) -> Option<Item> {
    let on_pillar = |pillars: &Pillars| {
        let half = PlanPoint { x: (pillars.size.x / 2.0).max(within), y: (pillars.size.y / 2.0).max(within) };
        pillars.middles().any(|middle| (at.x - middle.x).abs() <= half.x && (at.y - middle.y).abs() <= half.y)
    };
    if let Some(index) = hall.pillars.iter().rposition(on_pillar) {
        return Some(Item::Pillars(index));
    }
    let takes = |area: &KeepClear| around(area.area.iter().copied()).map_or(0.0, |rect| (rect.max.x - rect.min.x) * (rect.max.y - rect.min.y));
    let under = hall.keep_clear.iter().enumerate().filter(|(_, area)| contains(&area.area, at));
    under.min_by(|(_, a), (_, b)| takes(a).total_cmp(&takes(b))).map(|(index, _)| Item::Area(index))
}

fn contains(corners: &[PlanPoint], at: PlanPoint) -> bool {
    let edges = corners.iter().zip(corners.iter().cycle().skip(1));
    edges.filter(|(a, b)| (a.y > at.y) != (b.y > at.y) && at.x < a.x + (at.y - a.y) / (b.y - a.y) * (b.x - a.x)).count() % 2 == 1
}

impl Held {
    /// Takes hold of what lies at `at`, in the layout.
    pub fn at(hall: &Hall, at: PlanPoint, within: f64) -> Option<Held> {
        Some(Held { item: item_under(hall, at, within)?, from: at, start: hall.clone() })
    }

    /// The hall with it dragged to `to`, its place on a whole centimetre.
    pub fn dragged(&self, to: PlanPoint) -> Hall {
        let mut hall = self.start.clone();
        let Some(place) = place(&hall, self.item) else { return hall };
        let snapped = |place: f64, by: f64| ((place + by) / STEP).round() * STEP - place;
        shift(&mut hall, self.item, PlanPoint { x: snapped(place.x, to.x - self.from.x), y: snapped(place.y, to.y - self.from.y) });
        hall
    }
}

/// The rectangle around all of the hall, in the layout.
pub fn extent(hall: &Hall) -> Option<Rect> {
    let pillars = hall.pillars.iter().flat_map(|pillars| {
        let last = match pillars.place {
            PillarPlace::At(at) => at,
            PillarPlace::Grid { to, .. } => to,
        };
        let (first, half) = (first(pillars), PlanPoint { x: pillars.size.x / 2.0, y: pillars.size.y / 2.0 });
        [PlanPoint { x: first.x - half.x, y: first.y - half.y }, PlanPoint { x: last.x + half.x, y: last.y + half.y }]
    });
    around(hall.outline.iter().copied().chain(pillars).chain(hall.keep_clear.iter().flat_map(|area| area.area.iter().copied())))
}

/// The triangles filling an area of any shape that doesn't cross itself, by its corners' places,
/// each counterclockwise. A corner is cut off at a time, which for the most corners an area can
/// have, 1,000, takes a few milliseconds once.
pub fn triangles(corners: &[Point]) -> Vec<[u32; 3]> {
    let cross = |a: Point, b: Point, c: Point| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let twice: f64 = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum();
    let mut left: Vec<u32> = (0..corners.len() as u32).collect();
    if twice < 0.0 {
        left.reverse();
    }
    let at = |index: u32| corners[index as usize];
    let mut triangles = Vec::with_capacity(corners.len().saturating_sub(2));
    while left.len() > 2 {
        let count = left.len();
        let around = |k: usize| (left[(k + count - 1) % count], left[k], left[(k + 1) % count]);
        let ear = (0..count).find(|&k| {
            let (a, b, c) = around(k);
            let (pa, pb, pc) = (at(a), at(b), at(c));
            cross(pa, pb, pc) > 0.0
                && !left.iter().any(|&other| {
                    let point = at(other);
                    ![pa, pb, pc].contains(&point) && cross(pa, pb, point) >= 0.0 && cross(pb, pc, point) >= 0.0 && cross(pc, pa, point) >= 0.0
                })
        });
        // Corners on one line cut off nothing, and are left out.
        let k = ear.or_else(|| (0..count).find(|&k| { let (a, b, c) = around(k); cross(at(a), at(b), at(c)) == 0.0 })).unwrap_or(0);
        if ear.is_some() {
            let (a, b, c) = around(k);
            triangles.push([a, b, c]);
        }
        left.remove(k);
    }
    triangles
}

// ---------- What doesn't fit ----------

/// The open model as the canvas draws it.
#[derive(Clone, Copy)]
pub struct Drawn<'a> {
    pub model: &'a Model,
    /// The model as it runs, which has each object's middle.
    pub description: &'a ModelDescription,
    /// Where they are drawn, also while one is dragged.
    pub objects: &'a [ObjectView],
    /// How many models were drawn so far.
    pub generation: u64,
    /// Whether the model has no problems, so that its objects can be judged.
    pub can_be_judged: bool,
}

/// The objects that don't fit in the hall of the open model's layout, kept as the canvas draws
/// them: an object being dragged, or let go and not saved yet, is judged where it is drawn.
#[derive(Default)]
pub struct OutOfPlace {
    /// The model and the layouts as last looked at, by their counts of changes, and whether the
    /// model could be judged.
    looked: Option<(u64, u64, bool)>,
    model: u64,
    hall: Hall,
    stands: LayoutUse,
    /// Where each object was judged, by id, none for one to be judged again.
    judged: Vec<Option<Point>>,
    /// Whether some still wait to be judged, and with which object the next call goes on, so that
    /// each has its turn while the hall is dragged.
    unfinished: bool,
    next: usize,
    found: BTreeMap<u32, Vec<Misfit>>,
}

impl OutOfPlace {
    /// Judges what changed since the last call: every object after a change of the model, the hall
    /// or where it lies, and otherwise those drawn somewhere else than the model has
    /// them. After `within` the rest waits
    /// for the next call, what was found of it before staying as it is, so that thousands of
    /// objects never hold up a frame. Whether anything was judged again.
    pub fn follow(&mut self, drawn: Drawn, layouts: &Layouts, within: Duration) -> bool {
        let Drawn { model, description, objects, generation, can_be_judged } = drawn;
        let now = (generation, layouts.revision(), can_be_judged);
        if self.looked != Some(now) {
            self.looked = Some(now);
            let (hall, stands) = match layouts.models_hall().filter(|_| can_be_judged) {
                Some((hall, stands)) => (hall, stands.clone()),
                None => (&Hall::default(), LayoutUse::default()),
            };
            if self.model != generation || self.hall != *hall || self.stands != stands {
                self.model = generation;
                // The hall `why` words is the one judged against, and an area gone is in no words.
                if self.judged.len() != objects.len() || self.hall.keep_clear.len() != hall.keep_clear.len() || hall.is_empty() {
                    self.found.clear();
                }
                self.hall = hall.clone();
                self.stands = stands;
                self.judged = vec![None; objects.len()];
            }
        }
        self.unfinished = false;
        if self.hall.is_empty() || model.instances.len() != objects.len() {
            return false;
        }
        let from = Instant::now();
        let mut again = false;
        let first = self.next.min(objects.len());
        for index in (first..objects.len()).chain(0..first) {
            let object = &objects[index];
            if self.judged[index] == Some(object.centre) {
                continue;
            }
            if again && from.elapsed() >= within {
                self.unfinished = true;
                self.next = index;
                break;
            }
            again = true;
            let home = description.position(object.id).map_or(object.centre, |at| Point { x: at.x, y: at.y });
            let misfits = self.judge(model, index, Point { x: object.centre.x - home.x, y: object.centre.y - home.y });
            if misfits.is_empty() {
                self.found.remove(&object.id);
            } else {
                self.found.insert(object.id, misfits);
            }
            self.judged[index] = Some(object.centre);
        }
        again
    }

    /// What of the hall the object doesn't fit with, moved `by` from where the model has it.
    /// Moving it is the same as moving the hall the other way, so the model needn't be changed.
    fn judge(&self, model: &Model, index: usize, by: Point) -> Vec<Misfit> {
        let mut stands = self.stands.clone();
        (stands.position.x, stands.position.y) = (stands.position.x - by.x, stands.position.y - by.y);
        let mut misfits = model.misfits_of(index, &stands, &self.hall);
        for misfit in &mut misfits {
            (misfit.at.x, misfit.at.y) = (misfit.at.x + by.x, misfit.at.y + by.y);
        }
        misfits
    }

    /// Whether objects still wait to be judged, for which another frame is needed.
    pub fn unfinished(&self) -> bool {
        self.unfinished
    }

    /// The objects that don't fit, by id.
    pub fn ids(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.found.keys().copied()
    }

    /// Why an object doesn't fit, as Validate words it. The frame that takes in a model with fewer
    /// objects may still ask about one it no longer has.
    pub fn why(&self, model: &Model, id: u32) -> Vec<String> {
        self.found.get(&id).into_iter().flatten().filter(|misfit| misfit.instance < model.instances.len()).map(|misfit| model.misfit_warning(misfit, &self.stands, &self.hall).message).collect()
    }
}
